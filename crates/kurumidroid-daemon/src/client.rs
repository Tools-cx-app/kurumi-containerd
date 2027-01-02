// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use arc_swap::ArcSwapOption;
use kurumidroid_abi::signal::{Signal, SignalActionFlags, SignalHandler, set_signal_handler};
use kurumidroid_abi::terminal::{PollEvents, poll};
use kurumidroid_error::{ErrorContext as _, Result, bail, ensure};
use kurumidroid_host::process::ProcessHandle;
use kurumidroid_runtime::ContainerState;

use crate::{
    DaemonStatus, Operation, Request, Response, SERVE_COMMAND, WireRequestRef, read_frame,
    transport,
};

/// Batches root CLI diagnostics until the command connects, including autostart.
pub struct ClientLog;

static PENDING: ArcSwapOption<String> = ArcSwapOption::const_empty();

impl ClientLog {
    fn append(pending: &str, text: &str) -> String {
        const LIMIT: usize = 32 * 1024;
        if pending.len() + text.len() > LIMIT {
            return text[..text.floor_char_boundary(LIMIT)].to_owned();
        }
        [pending, text].concat()
    }

    fn take() -> String {
        PENDING.swap(None).map_or_default(Arc::unwrap_or_clone)
    }

    /// Forward diagnostics from local commands and failures without starting a daemon.
    pub fn finish() {
        let text = Self::take();
        if !text.is_empty()
            && let Ok(Some(connection)) = transport::lookup_primary()
        {
            let _ = connection.submit(&WireRequestRef {
                request: None,
                attach_stdio: false,
                client_log: &text,
            });
        }
    }
}

impl Write for ClientLog {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let text = String::from_utf8_lossy(bytes);
        // Retry against the new batch if a request drains the log during this append.
        PENDING.rcu(|current| {
            let pending = current.as_deref().map_or("", String::as_str);
            Some(Arc::new(Self::append(pending, &text)))
        });
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Root-verified identity and transport endpoint of a running daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DaemonPeer {
    pub pid: i32,
    pub endpoint: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveEndpoint {
    Primary,
    Legacy,
}

fn choose_active_endpoint(primary_containers: usize, legacy_containers: usize) -> ActiveEndpoint {
    if primary_containers == 0 && legacy_containers > 0 {
        ActiveEndpoint::Legacy
    } else {
        ActiveEndpoint::Primary
    }
}

/// Connects CLI or HTTP frontends to the daemon without sharing runtime process state.
#[derive(Clone)]
pub struct Client {
    executable: std::path::PathBuf,
    verbose: bool,
    owner: Option<i32>,
}

enum LiveReply {
    Confirmed(DaemonStatus, String),
    Rejected(String),
}

impl transport::Connection {
    fn control(self, operation: Operation) -> Result<Response> {
        let stream = self.submit(&WireRequestRef {
            request: Some(&Request {
                config: None,
                operation,
            }),
            attach_stdio: false,
            client_log: &ClientLog::take(),
        })?;
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        read_frame(stream)
    }

    fn submit(self, wire: &WireRequestRef<'_>) -> Result<UnixStream> {
        self.submit_with(
            wire,
            [
                io::stdin().as_fd(),
                io::stdout().as_fd(),
                io::stderr().as_fd(),
            ],
        )
    }
}

/// An outstanding container command with a pollable completion socket.
pub struct CommandHandle(UnixStream);

impl AsRawFd for CommandHandle {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

impl CommandHandle {
    /// Reads the exit status once the completion socket becomes readable.
    /// # Errors
    /// Returns daemon, transport or unexpected response errors.
    pub fn finish(self) -> Result<i32> {
        self.0.set_read_timeout(Some(Duration::from_secs(2)))?;
        match read_frame(self.0)? {
            Response::Status(code) => Ok(code),
            Response::Error(message) => bail!("{message}"),
            _ => bail!("unexpected daemon command response"),
        }
    }
}

impl Client {
    /// Starts a container command with private streams and no process-wide
    /// signal handlers, so independent HTTP requests can run concurrently.
    /// # Errors
    /// Returns errors from peer verification, transport or invalid operations.
    pub fn start_command(
        &self,
        request: &Request,
        streams: [BorrowedFd<'_>; 3],
    ) -> Result<CommandHandle> {
        ensure!(
            matches!(
                request.operation,
                Operation::Run { .. } | Operation::Enter { .. }
            ),
            "expected a container command"
        );
        let wire = WireRequestRef {
            request: Some(request),
            attach_stdio: true,
            client_log: "",
        };
        self.connect()?
            .submit_with(&wire, streams)
            .map(CommandHandle)
    }

    #[must_use]
    pub fn is_available(&self) -> bool {
        let Ok(Some(connection)) = self.existing() else {
            return false;
        };
        probe(connection).is_ok()
    }

    /// Returns the root-verified PID and endpoint of an already running daemon.
    /// This never starts a missing daemon.
    ///
    /// # Errors
    /// Returns transport or peer verification errors.
    pub fn peer(&self) -> Result<Option<DaemonPeer>> {
        Ok(self.existing()?.map(|connection| DaemonPeer {
            pid: connection.pid,
            endpoint: connection.endpoint,
        }))
    }

    #[must_use]
    pub fn for_parent() -> Self {
        Self {
            executable: std::path::PathBuf::new(),
            verbose: false,
            owner: Some(kurumidroid_abi::process::parent_pid()),
        }
    }

    #[must_use]
    pub fn new(executable: &Path, verbose: bool) -> Self {
        Self {
            executable: executable.to_path_buf(),
            verbose,
            owner: None,
        }
    }

    fn control_connection(&self) -> Result<Option<transport::Connection>> {
        ensure!(
            self.owner.is_none(),
            "a managed frontend cannot control its daemon"
        );
        self.existing()
    }

    fn running_daemon(&self) -> Result<transport::Connection> {
        self.control_connection()?
            .context("live reload requires a running daemon")
    }

    /// Restarts the daemon with this client's executable, or starts it if absent.
    /// Running containers terminate when their owning daemon exits.
    ///
    /// # Errors
    /// Returns errors from peer verification, shutdown, or replacement startup.
    pub fn reload_daemon(&self) -> Result<()> {
        self.restart(self.control_connection()?)
    }

    fn restart(&self, connection: Option<transport::Connection>) -> Result<()> {
        if let Some(connection) = connection {
            let daemon = ProcessHandle::open(connection.pid)?;
            // A reply on the original connection proves the peer was still alive
            // after pidfd_open, so a recycled PID cannot receive the signal.
            probe(connection)?;
            daemon.send_signal(Signal::Terminate)?;
            ensure!(
                daemon.wait_for_exit(Duration::from_secs(30))?,
                "timed out waiting for the daemon to exit"
            );
        }
        probe(self.connect()?)
    }

    /// Tries live replacement first. Returns `None` after a cold restart or initial startup.
    /// # Errors
    /// Returns transport, identity or restart errors. An unconfirmed takeover
    /// never triggers a restart.
    pub fn reload_or_restart(&self) -> Result<Option<(DaemonStatus, String)>> {
        let Some(connection) = self.control_connection()? else {
            probe(self.connect()?)?;
            return Ok(None);
        };
        let pid = connection.pid;
        let reason = match connection.control(Operation::DaemonStatus)? {
            Response::DaemonStatus(before) if before.pid == pid => {
                match self.request_live_reload(&before, false)? {
                    LiveReply::Confirmed(status, target) => return Ok(Some((status, target))),
                    LiveReply::Rejected(reason) => {
                        // A concurrent upgrade may have invalidated our expected status.
                        ensure!(
                            self.daemon_status()? == before,
                            "daemon changed during reload"
                        );
                        reason
                    }
                }
            }
            Response::Error(reason) => reason,
            _ => bail!("unexpected daemon status or peer identity"),
        };
        let connection = self.running_daemon()?;
        ensure!(connection.pid == pid, "daemon changed before cold restart");
        tracing::warn!(
            %reason,
            "live reload unavailable, falling back to a cold restart that stops managed containers"
        );
        self.restart(Some(connection))?;
        Ok(None)
    }

    /// Queries only the current instance. This never starts a missing daemon.
    /// # Errors
    /// Returns an error for legacy daemons, peer changes or transport failures.
    pub fn daemon_status(&self) -> Result<DaemonStatus> {
        let connection = self.running_daemon()?;
        let pid = connection.pid;
        match connection.control(Operation::DaemonStatus)? {
            Response::DaemonStatus(status) if status.pid == pid => Ok(status),
            Response::Error(reason) => {
                bail!("daemon status unavailable (live reload unsupported?): {reason}")
            }
            _ => bail!("unexpected daemon status or peer identity"),
        }
    }

    /// Checks or replaces the running daemon, never falling back to cold reload.
    /// # Errors
    /// Returns an error if preflight fails or takeover cannot be confirmed.
    pub fn live_reload(&self, check: bool) -> Result<(DaemonStatus, String)> {
        match self.request_live_reload(&self.daemon_status()?, check)? {
            LiveReply::Confirmed(status, target) => Ok((status, target)),
            LiveReply::Rejected(reason) => bail!("{reason}"),
        }
    }

    fn request_live_reload(&self, before: &DaemonStatus, check: bool) -> Result<LiveReply> {
        let target = crate::server::running_build()?;
        let connection = self.running_daemon()?;
        ensure!(connection.pid == before.pid, "daemon changed before reload");
        let result = connection.control(Operation::LiveReload {
            check,
            expected: before.clone(),
            target: target.clone(),
        });
        let failure = match result {
            Ok(Response::LiveReload {
                status,
                target: actual,
            }) if status.pid == before.pid
                && status.start_time == before.start_time
                && actual == target
                && if check {
                    &status == before
                } else {
                    status.build == target
                        && before.upgrades.checked_add(1) == Some(status.upgrades)
                } =>
            {
                return Ok(LiveReply::Confirmed(status, target));
            }
            Ok(Response::Error(reason)) => return Ok(LiveReply::Rejected(reason)),
            Ok(_) => "invalid takeover acknowledgement".to_owned(),
            Err(error) => format!("{error:#}"),
        };
        if check {
            bail!("preflight failed: {failure}");
        }
        // Do not resend the operation: it may already have committed.
        match self.daemon_status() {
            Ok(status) => bail!(
                "live reload outcome unknown ({failure}); current PID={}, build={}, upgrades={}",
                status.pid,
                status.build,
                status.upgrades
            ),
            Err(error) => {
                bail!("live reload outcome unknown ({failure}); status unavailable: {error:#}")
            }
        }
    }

    /// Sends one request, starting the daemon automatically when needed.
    ///
    /// # Errors
    /// Returns errors from startup, transport, or execution.
    pub fn request(&self, request: &Request) -> Result<Response> {
        ensure!(
            !matches!(request.operation, crate::Operation::Enter { .. }),
            "interactive login requires standard streams"
        );
        if let crate::Operation::Start { foreground } | crate::Operation::Restart { foreground } =
            request.operation
        {
            ensure!(
                !foreground
                    && !request
                        .config
                        .as_ref()
                        .is_some_and(|config| config.container.foreground),
                "foreground startup requires standard streams"
            );
        }
        self.send(request, false)
    }

    /// Sends a request with the calling process's standard streams attached.
    /// # Errors
    /// Returns startup, transport, or container operation failures.
    pub fn request_with_stdio(&self, request: &Request) -> Result<Response> {
        self.send(request, request.operation.uses_stdio())
    }

    fn send(&self, request: &Request, attach_stdio: bool) -> Result<Response> {
        ensure!(
            !matches!(
                request.operation,
                Operation::DaemonStatus | Operation::LiveReload { .. }
            ),
            "daemon control must not autostart"
        );
        let foreground = attach_stdio
            && matches!(
                request.operation,
                crate::Operation::Start { .. } | crate::Operation::Restart { .. }
            )
            && (matches!(
                request.operation,
                crate::Operation::Start { foreground: true }
                    | crate::Operation::Restart { foreground: true }
            ) || request
                .config
                .as_ref()
                .is_some_and(|config| config.container.foreground));
        let cancellable = matches!(request.operation, Operation::Run { .. });
        let _signals = (foreground || cancellable)
            .then(ForegroundSignals::install)
            .transpose()?;
        let stream = self
            .connect()?
            .submit(&WireRequestRef {
                request: Some(request),
                attach_stdio,
                client_log: &ClientLog::take(),
            })
            .context("failed to send daemon request")?;
        if foreground {
            self.wait_foreground(&stream, request)?;
        } else if cancellable {
            wait_command(&stream)?;
        }
        match read_frame(&stream).context("failed to receive daemon response")? {
            Response::Error(message) => bail!("{message}"),
            response => Ok(response),
        }
    }

    fn wait_foreground(&self, stream: &UnixStream, request: &Request) -> Result<()> {
        loop {
            if STOP_FOREGROUND.swap(0, Ordering::Relaxed) != 0 {
                let stop = Request {
                    config: request.config.clone(),
                    operation: crate::Operation::Stop,
                };
                if let Err(error) = self.request(&stop) {
                    tracing::debug!(%error, "foreground stop request failed");
                }
            }
            match poll([(stream.as_fd(), PollEvents::READABLE)], 100) {
                Ok([events]) if events.intersects(PollEvents::READABLE | PollEvents::HANGUP) => {
                    return Ok(());
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn existing(&self) -> Result<Option<transport::Connection>> {
        if let Some(owner) = self.owner {
            let connection = transport::lookup_primary()?;
            ensure!(
                connection.as_ref().is_some_and(|peer| peer.pid == owner),
                "daemon owner changed"
            );
            return Ok(connection);
        }
        let primary = transport::lookup_primary()?;
        let legacy = match transport::lookup_legacy() {
            Ok(connection) => connection,
            Err(error) => {
                tracing::debug!(
                    %error,
                    endpoint = transport::LEGACY_ENDPOINT,
                    "ignoring legacy daemon endpoint"
                );
                None
            }
        };
        match (primary, legacy) {
            (Some(primary), None) => Ok(Some(primary)),
            (None, Some(legacy)) => Ok(Some(legacy)),
            (None, None) => Ok(None),
            (Some(primary), Some(legacy)) => select_active_daemon(primary, legacy),
        }
    }

    fn connect(&self) -> Result<transport::Connection> {
        if let Some(connection) = self.existing()? {
            return Ok(connection);
        }
        tracing::debug!(endpoint = transport::ENDPOINT, "starting daemon");
        let mut command = Command::new(&self.executable);
        if self.verbose {
            command.arg("--verbose");
        }
        let mut child = command
            .arg(SERVE_COMMAND)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("failed to launch daemon")?;
        let mut line = String::new();
        let stdout = child
            .stdout
            .take()
            .context("daemon startup channel is missing")?;
        BufReader::new(stdout).read_line(&mut line)?;
        if line.trim_end() != "ready" {
            let status = child.wait()?;
            bail!("daemon failed to start ({status}): {}", line.trim_end());
        }
        let status = child.wait().context("failed to reap daemon launcher")?;
        ensure!(status.success(), "daemon launcher failed: {status}");
        let connection = transport::lookup_primary()?
            .context("daemon announced readiness but connection failed")?;
        tracing::debug!(endpoint = transport::ENDPOINT, "daemon ready");
        Ok(connection)
    }
}

fn select_active_daemon(
    primary: transport::Connection,
    legacy: transport::Connection,
) -> Result<Option<transport::Connection>> {
    let primary_count = probe_containers(primary).map_or(0, |states| states.len());
    if primary_count > 0 {
        return transport::lookup_primary();
    }
    let legacy_count = probe_containers(legacy).map_or(0, |states| states.len());
    match choose_active_endpoint(primary_count, legacy_count) {
        ActiveEndpoint::Legacy => transport::lookup_legacy(),
        ActiveEndpoint::Primary => transport::lookup_primary(),
    }
}

fn probe_containers(connection: transport::Connection) -> Result<Vec<ContainerState>> {
    let stream = connection.submit(&WireRequestRef {
        request: Some(&Request {
            config: None,
            operation: Operation::List,
        }),
        client_log: "",
        attach_stdio: false,
    })?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    match read_frame(stream).context("daemon did not answer readiness probe")? {
        Response::Containers(states) => Ok(states),
        Response::Error(message) => bail!("{message}"),
        response => bail!("unexpected daemon response: {response:?}"),
    }
}

fn probe(connection: transport::Connection) -> Result<()> {
    probe_containers(connection).map(|_| ())
}

fn wait_command(mut stream: &UnixStream) -> Result<()> {
    loop {
        let signal = STOP_FOREGROUND.swap(0, Ordering::Relaxed);
        if signal != 0 {
            stream.write_all(&[u8::try_from(signal)?])?;
        }
        match poll([(stream.as_fd(), PollEvents::READABLE)], 100) {
            Ok([events]) if events.intersects(PollEvents::READABLE | PollEvents::HANGUP) => {
                return Ok(());
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
}

static STOP_FOREGROUND: AtomicI32 = AtomicI32::new(0);

struct ForegroundSignals;

impl ForegroundSignals {
    fn install() -> Result<Self> {
        extern "C" fn record(signal: i32) {
            STOP_FOREGROUND.store(signal, Ordering::Relaxed);
        }
        STOP_FOREGROUND.store(0, Ordering::Relaxed);
        for signal in [Signal::Interrupt, Signal::Terminate] {
            set_signal_handler(
                signal,
                SignalHandler::Handler(record),
                SignalActionFlags::empty(),
            )?;
        }
        Ok(Self)
    }
}

impl Drop for ForegroundSignals {
    fn drop(&mut self) {
        for signal in [Signal::Interrupt, Signal::Terminate] {
            let _ = set_signal_handler(signal, SignalHandler::Default, SignalActionFlags::empty());
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/client/tests.rs"]
mod tests;
