// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs::{self, File, Permissions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fs2::FileExt;
use kurumi_containerd_error::{ErrorContext as _, Result, RuntimeError, ensure};
use kurumi_containerd_abi::process::{ForkResult, StandardStream, WaitStatus};
use kurumi_containerd_abi::process::{duplicate_standard_stream, fork};
use kurumi_containerd_abi::process::{set_child_subreaper, setsid, waitpid};
use kurumi_containerd_abi::signal::{Signal, SignalActionFlags, SignalHandler, set_signal_handler};
use kurumi_containerd_abi::terminal::{PollEvents, poll, receive_stream_fds};
use kurumi_containerd_host::logs::{LogFile, socket_directory};
use tracing::level_filters::LevelFilter;
use uds::UnixStreamExt;

use crate::service::{Job, Service};
use crate::{Response, SOCKET_PATH, WireRequest, read_frame, write_frame};

static STOPPING: AtomicBool = AtomicBool::new(false);

extern "C" fn request_shutdown(_: i32) {
    STOPPING.store(true, Ordering::Relaxed);
}

/// Runs the single-threaded daemon process and acknowledges startup on stdout.
///
/// # Errors
/// Returns errors for missing privileges, socket setup, or listener failure.
pub fn serve(verbose: bool) -> Result<()> {
    if !detach()? {
        return Ok(());
    }
    let (listener, lock) = match bind() {
        Ok(Some(bound)) => bound,
        Ok(None) => {
            println!("ready");
            return Ok(());
        }
        Err(error) => {
            println!("{error:#}");
            return Err(error);
        }
    };
    let result = run_server(listener, &lock, verbose);
    if let Err(error) = &result {
        tracing::error!(error = %format_args!("{error:#}"), "daemon failed");
        println!("{error:#}");
    }
    let _ = fs::remove_file(SOCKET_PATH);
    result
}

fn run_server(listener: UnixListener, lock: &File, verbose: bool) -> Result<()> {
    let log = LogFile::Daemon.open()?;
    tracing_subscriber::fmt()
        .with_max_level(if verbose {
            LevelFilter::DEBUG
        } else {
            LevelFilter::INFO
        })
        .with_target(false)
        .with_ansi(false)
        .with_writer(log)
        .try_init()
        .map_err(|error| {
            RuntimeError::Message(format!("failed to initialize daemon logging: {error}"))
        })?;
    set_child_subreaper()?;
    let null = File::options().read(true).write(true).open("/dev/null")?;
    for signal in [Signal::Terminate, Signal::Interrupt, Signal::Hangup] {
        set_signal_handler(
            signal,
            SignalHandler::Handler(request_shutdown),
            SignalActionFlags::empty(),
        )?;
    }
    let mut workers = Workers::default();
    if let Err(error) = workers.launch_api() {
        tracing::error!(%error, "HTTP API unavailable; continuing with Unix socket only");
    }
    tracing::info!(
        pid = std::process::id(),
        socket = SOCKET_PATH,
        "daemon started"
    );
    println!("ready");
    io::stdout().flush()?;
    duplicate_standard_stream(&null, StandardStream::Input)?;
    duplicate_standard_stream(&null, StandardStream::Output)?;
    duplicate_standard_stream(&null, StandardStream::Error)?;
    drop(null);
    let result = event_loop(listener, lock, workers);
    tracing::info!("daemon stopped");
    result
}

/// Double-forks before serving so the final process is adopted by init and
/// cannot acquire a controlling terminal as a session leader.
#[allow(unsafe_code)]
fn detach() -> Result<bool> {
    // SAFETY: the daemon entry point is single-threaded and all fork branches
    // either continue initialization or exit without starting additional threads.
    match unsafe { fork() }? {
        ForkResult::Parent { child } => {
            let status = loop {
                match waitpid(child, false) {
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    result => break result?,
                }
            };
            ensure!(
                matches!(status, WaitStatus::Exited(_, 0)),
                "daemon detachment failed: {status:?}"
            );
            Ok(false)
        }
        ForkResult::Child => {
            setsid()?;
            // SAFETY: the first child remains single-threaded. Its parent branch
            // exits immediately, allowing init to adopt the final daemon process.
            match unsafe { fork() }? {
                ForkResult::Parent { .. } => std::process::exit(0),
                ForkResult::Child => Ok(true),
            }
        }
    }
}

fn bind() -> Result<Option<(UnixListener, File)>> {
    let path = Path::new(SOCKET_PATH);
    let lock = socket_directory()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match FileExt::try_lock_exclusive(&lock) {
            Ok(()) => break,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if UnixStream::connect(path).is_ok() {
                    return Ok(None);
                }
                if Instant::now() >= deadline {
                    return Err(error).context("previous daemon workers did not finish cleanup");
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => return Err(error.into()),
        }
    }
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.file_type().is_socket() && metadata.uid() == 0,
                "refusing to replace unexpected socket path {}",
                path.display()
            );
            match UnixStream::connect(path) {
                Ok(_) => return Ok(None),
                Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                    fs::remove_file(path)?;
                }
                Err(error) => return Err(error).context("failed to probe existing daemon socket"),
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o600))?;
    Ok(Some((listener, lock)))
}

#[allow(unsafe_code)]
fn event_loop(listener: UnixListener, _lock: &File, mut workers: Workers) -> Result<()> {
    let mut service = Service::default();
    let mut sequence = 0_u64;
    while !STOPPING.load(Ordering::Relaxed) {
        workers.reap();
        match poll([(listener.as_fd(), PollEvents::READABLE)], 100) {
            Ok([events]) if events.contains(PollEvents::READABLE) => {}
            Ok(_) => continue,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
        let (stream, _) = listener.accept()?;
        let credentials = stream.initial_peer_credentials()?;
        let client_pid = credentials.pid().map(std::num::NonZeroU32::get);
        if credentials.euid() != 0 {
            tracing::warn!(client_pid, uid = credentials.euid(), "request rejected");
            continue;
        }
        sequence = sequence.wrapping_add(1);
        let prepared = match prepare(&mut service, &stream, sequence, client_pid) {
            Ok(prepared) => prepared,
            Err(error) => {
                tracing::warn!(request_id = sequence, client_pid, error = %format_args!("{error:#}"), "request rejected");
                reply(&stream, &Response::Error(format!("{error:#}")));
                continue;
            }
        };
        let Prepared { job, stdio, log } = prepared;
        let job = match job {
            Ok(job) => job,
            Err(response) => {
                log.complete(&response);
                reply(&stream, &response);
                continue;
            }
        };
        let cancellable = job.cancellable();
        let (shutdown, control) = UnixStream::pair()?;
        // SAFETY: this process is single-threaded. The request worker owns its job
        // and can use the runtime's existing single-threaded fork and namespace paths.
        match unsafe { fork() } {
            Ok(ForkResult::Parent { child }) => {
                workers.0.push((child, shutdown));
            }
            Ok(ForkResult::Child) => {
                drop(listener);
                drop(shutdown);
                // Other supervisors must observe EOF when the daemon exits.
                // Do not run the parent's shutdown guard in a forked child.
                workers.0.clear();
                for signal in [Signal::Terminate, Signal::Interrupt, Signal::Hangup] {
                    set_signal_handler(signal, SignalHandler::Default, SignalActionFlags::empty())?;
                }
                let result = crate::worker::supervise(
                    stream,
                    control,
                    || {
                        let attached = attach_stdio(&stdio);
                        drop(stdio);
                        attached.and_then(|()| job.execute())
                    },
                    cancellable,
                );
                match result {
                    Ok((stream, response)) => {
                        log.complete(&response);
                        reply(&stream, &response);
                    }
                    Err(error) => {
                        log.complete(&Response::Error(format!("{error:#}")));
                    }
                }
                std::process::exit(0);
            }
            Err(error) => {
                let response = Response::Error(format!("failed to fork daemon worker: {error}"));
                log.complete(&response);
                reply(&stream, &response);
            }
        }
    }
    drop(listener);
    drop(workers);
    service.shutdown()
}

#[derive(Default)]
struct Workers(Vec<(i32, UnixStream)>);

impl Workers {
    fn launch_api(&mut self) -> Result<()> {
        let (mut control, child) = UnixStream::pair()?;
        control.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut process = Command::new(std::env::current_exe()?)
            .arg("__api")
            .stdin(Stdio::from(OwnedFd::from(child.try_clone()?)))
            .stdout(Stdio::from(OwnedFd::from(child)))
            .stderr(LogFile::Daemon.open()?)
            .spawn()?;
        let mut ready = [0];
        if control.read_exact(&mut ready).is_err() || ready != *b"R" {
            let _ = process.kill();
            let _ = process.wait();
            return Err(RuntimeError::Message(
                "API failed its startup handshake".into(),
            ));
        }
        self.0.push((i32::try_from(process.id())?, control));
        tracing::info!(pid = process.id(), "HTTP API started");
        Ok(())
    }

    fn reap(&mut self) {
        // Reap adopted monitors too, but retain supervisor PIDs until waitpid
        // confirms exit so shutdown never signals a recycled process.
        while let Ok(WaitStatus::Exited(pid, _) | WaitStatus::Signaled(pid, _, _)) =
            waitpid(-1, true)
        {
            self.0.retain(|(worker, _)| *worker != pid);
        }
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        // Closing every control channel requests cancellation concurrently.
        let children: Vec<_> = self.0.drain(..).map(|(pid, _)| pid).collect();
        for child in children {
            loop {
                match waitpid(child, false) {
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    _ => break,
                }
            }
        }
    }
}

struct Prepared {
    job: Result<Job, Response>,
    stdio: Vec<OwnedFd>,
    log: RequestLog,
}

struct RequestLog {
    id: u64,
    client_pid: Option<u32>,
    operation: &'static str,
    container: Option<String>,
    started: Instant,
}

impl RequestLog {
    fn complete(&self, response: &Response) {
        let (status, exit_code, error) = match response {
            Response::Error(message) => ("error", None, Some(message.as_str())),
            Response::Status(code) => ("completed", Some(*code), None),
            _ => ("ok", None, None),
        };
        tracing::info!(
            request_id = self.id,
            client_pid = self.client_pid,
            operation = self.operation,
            container = self.container.as_deref(),
            status,
            exit_code,
            error,
            elapsed_ms = self.started.elapsed().as_millis(),
            "request completed"
        );
    }
}

fn prepare(
    service: &mut Service,
    stream: &UnixStream,
    id: u64,
    client_pid: Option<u32>,
) -> Result<Prepared> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let wire: WireRequest = read_frame(stream)?;
    let request = wire.request;
    let log = RequestLog {
        id,
        client_pid,
        operation: request.operation.name(),
        container: request
            .config
            .as_ref()
            .map(|config| config.container.name.clone()),
        started: Instant::now(),
    };
    tracing::info!(
        request_id = id,
        client_pid,
        operation = log.operation,
        container = log.container.as_deref(),
        "request received"
    );
    let stdio = if wire.attach_stdio {
        receive_stream_fds(stream, 3)?
    } else {
        Vec::new()
    };
    let job = match service.prepare(request) {
        Ok(job) => job,
        Err(error) => Err(Response::Error(format!("{error:#}"))),
    };
    Ok(Prepared { job, stdio, log })
}

fn attach_stdio(descriptors: &[OwnedFd]) -> Result<()> {
    if let [stdin, stdout, stderr] = descriptors {
        duplicate_standard_stream(stdin, StandardStream::Input)?;
        duplicate_standard_stream(stdout, StandardStream::Output)?;
        duplicate_standard_stream(stderr, StandardStream::Error)?;
    }
    Ok(())
}

fn reply(stream: &UnixStream, response: &Response) {
    if let Err(error) = write_frame(stream, response) {
        tracing::debug!(%error, "could not deliver daemon response");
    }
}
