// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fs2::FileExt;
use kurumi_containerd_abi::process::{ForkResult, StandardStream, WaitStatus};
use kurumi_containerd_abi::process::{duplicate_standard_stream, fork};
use kurumi_containerd_abi::process::{set_child_subreaper, setsid, waitpid};
use kurumi_containerd_abi::signal::{
    Signal, SignalActionFlags, SignalHandler, SignalMask, set_signal_handler,
};
use kurumi_containerd_abi::terminal::{PollEvents, poll, receive_fds, send_fds};
use kurumi_containerd_error::{ErrorContext as _, Result, RuntimeError, ensure};
use kurumi_containerd_host::logs::{set_console_channel, socket_directory};
use tracing::level_filters::LevelFilter;

use crate::service::{Job, Service};
use crate::{Operation, Response, transport, write_frame};

#[path = "reload.rs"]
mod reload;
pub use reload::{DaemonStatus, handoff_entry};
pub(crate) use reload::running_build;

const SHUTDOWN: [Signal; 3] = [Signal::Terminate, Signal::Interrupt, Signal::Hangup];

static STOPPING: AtomicBool = AtomicBool::new(false);

extern "C" fn request_shutdown(_: i32) {
    STOPPING.store(true, Ordering::Relaxed);
}

/// Runs the single-threaded daemon process and acknowledges startup on stdout.
///
/// # Errors
/// Returns errors for missing privileges, transport setup, or listener failure.
pub fn serve(verbose: bool) -> Result<()> {
    if !detach()? {
        return Ok(());
    }
    let (diagnostics, daemon) = UnixDatagram::pair()?;
    diagnostics.set_nonblocking(true)?;
    let (lock, workers, listener) = match bind(
        #[cfg(target_os = "android")]
        &diagnostics,
    ) {
        Ok(Some(bound)) => bound,
        Ok(None) => {
            let _ = startup_line("ready");
            return Ok(());
        }
        Err(error) => {
            report_startup_logs(&daemon);
            let _ = startup_line(&format!("{error:#}"));
            return Err(error);
        }
    };
    let result = run_server(&lock, workers, listener, verbose, diagnostics, daemon);
    if let Err(error) = &result {
        tracing::error!(error = %format_args!("{error:#}"), "daemon failed");
        let _ = startup_line(&format!("{error:#}"));
    }
    remove_endpoint();
    result
}

fn remove_endpoint() {
    #[cfg(target_os = "linux")]
    let _ = std::fs::remove_file(crate::SOCKET_PATH);
}

fn initialize(verbose: bool, diagnostics: &UnixDatagram) -> Result<()> {
    let log = File::from(OwnedFd::from(diagnostics.try_clone()?));
    tracing_subscriber::fmt()
        .with_max_level(if verbose {
            LevelFilter::DEBUG
        } else {
            LevelFilter::INFO
        })
        .with_target(false)
        .with_ansi(false)
        .log_internal_errors(false)
        .with_writer(log)
        .try_init()
        .map_err(|error| {
            RuntimeError::Message(format!("failed to initialize daemon logging: {error}"))
        })?;
    set_child_subreaper()?;
    for signal in SHUTDOWN {
        set_signal_handler(
            signal,
            SignalHandler::Handler(request_shutdown),
            SignalActionFlags::empty(),
        )?;
    }
    Ok(())
}

fn run_server(
    lock: &File,
    mut workers: Workers,
    listener: transport::Listener,
    verbose: bool,
    diagnostics: UnixDatagram,
    daemon: UnixDatagram,
) -> Result<()> {
    initialize(verbose, &diagnostics)?;
    SignalMask::unblock(&SHUTDOWN)?;
    let installation = std::env::current_exe()?;
    let null = File::options().read(true).write(true).open("/dev/null")?;
    let (client_log, client) = UnixDatagram::pair()?;
    client_log.set_nonblocking(true)?;
    let (console, container) = UnixDatagram::pair()?;
    console.set_write_timeout(Some(Duration::from_millis(5)))?;
    set_console_channel(console.try_clone()?)?;
    let logs = LogReceivers {
        daemon,
        client,
        container,
    };
    match launch_frontend(Role::Api, &diagnostics, Some(&logs)) {
        Ok(frontend) => workers.0.push(frontend),
        Err(error) => {
            let _ = writeln!(io::stderr(), "HTTP API unavailable: {error:#}");
            report_startup_logs(&logs.daemon);
        }
    }
    drop(logs);
    tracing::info!(
        pid = std::process::id(),
        endpoint = transport::ENDPOINT,
        "daemon started"
    );
    startup_line("ready")?;
    duplicate_standard_stream(&null, StandardStream::Input)?;
    duplicate_standard_stream(&null, StandardStream::Output)?;
    duplicate_standard_stream(&null, StandardStream::Error)?;
    drop(null);
    event_loop(
        Server {
            lock,
            workers,
            listener,
            service: Service::default(),
            diagnostics,
            client_log,
            console,
            verbose,
            sequence: 0,
            upgrades: 0,
            installation,
        },
        None,
    )
}

// A failed frontend cannot serve its own startup errors. Forward queued diagnostics
// to the launching CLI before the daemon detaches its standard streams.
fn report_startup_logs(channel: &UnixDatagram) {
    if channel.set_nonblocking(true).is_ok() {
        let mut buffer = [0; 16 * 1024];
        while let Ok(size) = channel.recv(&mut buffer) {
            let _ = io::stderr().write_all(&buffer[..size]);
        }
    }
}

fn startup_line(line: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    match writeln!(stdout, "{line}").and_then(|()| stdout.flush()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(error) => Err(error),
    }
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

fn bind(
    #[cfg(target_os = "android")] diagnostics: &UnixDatagram,
) -> Result<Option<(File, Workers, transport::Listener)>> {
    let lock = socket_directory()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match FileExt::try_lock_exclusive(&lock) {
            Ok(()) => break,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if transport::lookup()?.is_some() {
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
    #[cfg(target_os = "linux")]
    let (workers, listener) = {
        let Some(listener) = transport::bind()? else {
            return Ok(None);
        };
        (Workers::default(), listener)
    };
    #[cfg(target_os = "android")]
    let (workers, listener) = {
        let frontend = launch_frontend(Role::Binder, diagnostics, None)?;
        let listener = frontend.control.try_clone()?;
        (Workers(vec![frontend]), listener)
    };
    Ok(Some((lock, workers, listener)))
}

struct Server<'a> {
    lock: &'a File,
    workers: Workers,
    listener: transport::Listener,
    service: Service,
    diagnostics: UnixDatagram,
    client_log: UnixDatagram,
    console: UnixDatagram,
    verbose: bool,
    sequence: u64,
    upgrades: u64,
    installation: PathBuf,
}

#[cfg(target_os = "android")]
fn check_binder(workers: &[Worker]) -> Result<()> {
    let binder = workers
        .iter()
        .find(|worker| worker.role == Role::Binder)
        .context("Binder frontend exited")?;
    // The peer can close before waitpid reports exit. Poll only for errors and
    // hangup, leaving queued Binder requests for the dispatch loop.
    let [events] = poll([(binder.control.as_fd(), PollEvents::empty())], 0)
        .context("failed to poll Binder forwarding channel")?;
    ensure!(events.is_empty(), "Binder forwarding channel disconnected");
    Ok(())
}

fn acknowledge(server: &mut Server<'_>, stream: &UnixStream, response: &Response) {
    server.workers.reap();
    #[cfg(target_os = "android")]
    if let Err(error) = check_binder(&server.workers.0) {
        reply(
            stream,
            &Response::Error(format!("daemon takeover failed: {error:#}")),
        );
        return;
    }
    if STOPPING.load(Ordering::Relaxed) {
        reply(
            stream,
            &Response::Error("daemon shutting down during takeover".into()),
        );
    } else {
        tracing::info!(
            request_id = server.sequence,
            upgrades = server.upgrades,
            ?response,
            "daemon resumed"
        );
        reply(stream, response);
    }
}

#[allow(unsafe_code)]
fn event_loop(mut server: Server<'_>, takeover: Option<(UnixStream, Response)>) -> Result<()> {
    if let Some((stream, response)) = takeover {
        acknowledge(&mut server, &stream, &response);
    }
    let result = loop {
        if STOPPING.load(Ordering::Relaxed) {
            break Ok(());
        }
        server.workers.reap();
        match poll([(server.listener.as_fd(), PollEvents::READABLE)], 100) {
            Ok([events]) if events.contains(PollEvents::READABLE) => {}
            Ok([events]) if events.intersects(PollEvents::HANGUP | PollEvents::ERROR) => {
                break Err(io::Error::other("daemon transport disconnected").into());
            }
            Ok(_) => continue,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => break Err(error.into()),
        }
        let (stream, client_pid) = match transport::accept(&server.listener) {
            Ok(Some(accepted)) => accepted,
            Ok(None) => continue,
            Err(error) => break Err(error),
        };
        server.sequence = server.sequence.wrapping_add(1);
        let sequence = server.sequence;
        let prepared = match prepare(&mut server, &stream, sequence, client_pid) {
            Ok(Some(prepared)) => prepared,
            Ok(None) => continue,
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
                server.workers.0.push(Worker {
                    pid: child,
                    control: shutdown,
                    role: Role::Supervisor,
                });
            }
            Ok(ForkResult::Child) => {
                drop(server.listener);
                drop(shutdown);
                // Other supervisors must observe EOF when the daemon exits.
                // Do not run the parent's shutdown guard in a forked child.
                server.workers.0.clear();
                for signal in SHUTDOWN {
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
    };
    drop(server.listener);
    drop(server.workers);
    server.service.shutdown()?;
    tracing::info!("daemon stopped");
    result
}

#[derive(Default)]
struct Workers(Vec<Worker>);

struct Worker {
    pid: i32,
    control: UnixStream,
    role: Role,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Role {
    Api,
    #[cfg(target_os = "android")]
    Binder,
    Supervisor,
}

/// Anonymous channels passed only to the daemon-managed API process.
pub struct LogReceivers {
    pub daemon: UnixDatagram,
    pub client: UnixDatagram,
    pub container: UnixDatagram,
}

impl LogReceivers {
    fn send(&self, control: &UnixStream) -> io::Result<()> {
        send_fds(
            control.as_fd(),
            &[
                self.daemon.as_raw_fd(),
                self.client.as_raw_fd(),
                self.container.as_raw_fd(),
            ],
        )
    }

    /// Accepts the log channels on the frontend's existing control connection.
    /// # Errors
    /// Returns an error if the daemon did not send all three descriptors.
    pub fn receive(control: impl AsFd) -> io::Result<Self> {
        let [daemon, client, container]: [OwnedFd; 3] = receive_fds(control.as_fd(), 3)?
            .try_into()
            .map_err(|_| io::Error::other("missing log channels"))?;
        Ok(Self {
            daemon: daemon.into(),
            client: client.into(),
            container: container.into(),
        })
    }
}

fn launch_frontend(
    role: Role,
    diagnostics: &UnixDatagram,
    logs: Option<&LogReceivers>,
) -> Result<Worker> {
    let command = match role {
        Role::Api => "__api",
        #[cfg(target_os = "android")]
        Role::Binder => "__binder",
        Role::Supervisor => unreachable!("not a frontend"),
    };
    let (mut control, child) = UnixStream::pair()?;
    control.set_read_timeout(Some(Duration::from_secs(10)))?;
    if let Some(logs) = logs {
        logs.send(&control)?;
    }
    let mut process = Command::new(std::env::current_exe()?)
        .arg(command)
        .stdin(Stdio::from(OwnedFd::from(child.try_clone()?)))
        .stdout(Stdio::from(OwnedFd::from(child)))
        .stderr(Stdio::from(OwnedFd::from(diagnostics.try_clone()?)))
        .spawn()?;
    let mut ready = [0];
    if control.read_exact(&mut ready).is_err() || ready != *b"R" {
        let _ = process.kill();
        let _ = process.wait();
        return Err(RuntimeError::Message(format!(
            "{command} failed its startup handshake"
        )));
    }
    tracing::info!(pid = process.id(), command, "daemon frontend started");
    Ok(Worker {
        pid: i32::try_from(process.id())?,
        control,
        role,
    })
}

impl Workers {
    fn reap(&mut self) {
        // Reap adopted monitors too, but retain supervisor PIDs until waitpid
        // confirms exit so shutdown never signals a recycled process.
        while let Ok(WaitStatus::Exited(pid, _) | WaitStatus::Signaled(pid, _, _)) =
            waitpid(-1, true)
        {
            self.0.retain(|worker| worker.pid != pid);
        }
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        // Closing every control channel requests cancellation concurrently.
        let children: Vec<_> = self.0.drain(..).map(|worker| worker.pid).collect();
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
    server: &mut Server<'_>,
    stream: &UnixStream,
    id: u64,
    client_pid: Option<u32>,
) -> Result<Option<Prepared>> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let (wire, stdio) = transport::read_request(stream)?;
    if !wire.client_log.is_empty() {
        let _ = server.client_log.send(wire.client_log.as_bytes());
    }
    let Some(request) = wire.request else {
        ensure!(
            !wire.attach_stdio && !wire.client_log.is_empty(),
            "empty daemon request"
        );
        return Ok(None);
    };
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
    let result = match request.operation {
        Operation::DaemonStatus => Ok(Err(Response::DaemonStatus(server.status()?))),
        Operation::LiveReload {
            check,
            expected,
            target,
        } => {
            ensure!(
                stdio.is_empty() && request.config.is_none(),
                "unexpected reload attachments"
            );
            server
                .reload(stream, client_pid, check, expected, target)
                .map(Err)
        }
        _ => server.service.prepare(request),
    };
    let job = match result {
        Ok(job) => job,
        Err(error) => Err(Response::Error(format!("{error:#}"))),
    };
    Ok(Some(Prepared { job, stdio, log }))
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
