// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    fs,
    io::Write,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
        unix::fs::MetadataExt,
    },
    path::Path,
    sync::atomic::{AtomicI32, Ordering},
    thread,
};

use kurumidroid_abi::{
    fs::{MountFlags, file_owner, mount, set_file_mode, unmount},
    process::{
        NamespaceFlags, WaitStatus, dup_stdio, effective_gid, effective_uid, is_interrupted,
        is_io_error, is_would_block, read, setsid, unshare, waitpid, write,
    },
    signal::{Signal, SignalActionFlags, SignalHandler, SignalNumber, set_signal_handler},
    terminal::{
        PollEvents, PtyPair, TerminalSettings, WindowSize, is_terminal, make_raw, open_pty, poll,
        pty_number, receive_fds, send_fds, set_controlling_terminal, set_nonblocking,
        set_terminal_settings, set_terminal_size, terminal_settings, terminal_size,
    },
};

use super::logs::ConsoleLog;
use super::process::ProcessHandle;
use crate::{Result, error::ErrorContext as _};

static FORWARDED_SIGNAL: AtomicI32 = AtomicI32::new(0);
const PTY_MODE: u32 = 0o620;

#[derive(Default)]
struct PrivateDevpts {
    mounted: bool,
    bound_ptmx: bool,
}

impl PrivateDevpts {
    fn open(&mut self, size: Option<&WindowSize>) -> Result<PtyPair> {
        mount(
            Some(Path::new("devpts")),
            Path::new("/dev/pts"),
            Some("devpts"),
            MountFlags::NOSUID | MountFlags::NOEXEC,
            Some("newinstance,ptmxmode=0666,mode=0620"),
        )
        .context("failed to mount private console devpts")?;
        self.mounted = true;
        // A symlink to pts/ptmx already follows the new mount. An inherited
        // bind mount may still point at the previous instance.
        let source = Path::new("/dev/pts/ptmx");
        let target = Path::new("/dev/ptmx");
        let private = fs::metadata(source).context("private devpts has no ptmx")?;
        let current = fs::metadata(target).context("failed to inspect /dev/ptmx")?;
        if (current.dev(), current.ino()) != (private.dev(), private.ino()) {
            mount(Some(source), target, None, MountFlags::BIND, None)
                .context("failed to bind private console ptmx")?;
            self.bound_ptmx = true;
        }
        open_pty(size, None).context("failed to allocate private PTY")
    }

    fn restore(self) -> Result<()> {
        // Never resolve /dev/pts/N against a different instance from the master.
        if self.bound_ptmx {
            unmount(Path::new("/dev/ptmx"), true).context("failed to restore console ptmx")?;
        }
        if self.mounted {
            unmount(Path::new("/dev/pts"), true).context("failed to restore console devpts")?;
        }
        Ok(())
    }
}

/// Tries a private PTY after the monitor has disabled mount propagation.
/// Returns `None` when the original mounts are ready for ownership fallback.
///
/// # Errors
/// Returns an error if the original PTY paths cannot be restored.
pub fn try_monitor_pty() -> Result<Option<PtyPair>> {
    let mut mounts = PrivateDevpts::default();
    match mounts.open(None) {
        Ok(pty) => Ok(Some(pty)),
        Err(error) => {
            mounts
                .restore()
                .with_context(|| format!("private PTY failed: {error:#}"))?;
            tracing::warn!(%error, "using host PTY ownership for the console");
            Ok(None)
        }
    }
}

fn open_isolated_pty(size: Option<WindowSize>) -> Result<PtyPair> {
    // Only the descriptors survive this thread. A failed mount attempt cannot
    // affect the calling worker's namespace or its fallback allocation.
    thread::Builder::new()
        .spawn(move || {
            unshare(NamespaceFlags::MOUNT).context("failed to isolate PTY mounts")?;
            mount(
                None,
                Path::new("/"),
                None,
                MountFlags::REC | MountFlags::PRIVATE,
                None,
            )
            .context("failed to make PTY mount tree private")?;
            PrivateDevpts::default().open(size.as_ref())
        })?
        .join()
        .map_err(|_| std::io::Error::other("PTY allocation thread panicked"))?
}

/// Opens a private session PTY, falling back to the caller's PTY ownership.
///
/// # Errors
/// Returns an error if both allocation methods fail.
pub fn open_session_pty(size: Option<WindowSize>) -> Result<PtyPair> {
    open_isolated_pty(size).or_else(|error| {
        tracing::warn!(%error, "using host PTY ownership for the session");
        with_stdio(|sources| open_owned_pty(size.as_ref(), sources))
            .with_context(|| format!("private PTY failed: {error:#}, host PTY fallback failed"))
    })
}

fn with_stdio<T>(use_fds: impl FnOnce(&[BorrowedFd<'_>]) -> T) -> T {
    use_fds(&[
        std::io::stdin().as_fd(),
        std::io::stdout().as_fd(),
        std::io::stderr().as_fd(),
    ])
}

fn open_owned_pty(size: Option<&WindowSize>, sources: &[BorrowedFd<'_>]) -> Result<PtyPair> {
    let owner = if effective_uid() == 0 {
        console_pty_owner(
            sources,
            std::env::var("SUDO_UID").ok().as_deref(),
            std::env::var("SUDO_GID").ok().as_deref(),
            effective_gid(),
        )
    } else {
        None
    };
    let pair = open_pty(size, owner).context("failed to allocate host PTY")?;
    let _ = set_file_mode(pair.slave.as_fd(), PTY_MODE);
    Ok(pair)
}

pub struct Console {
    pub master: OwnedFd,
    pub slave_path: String,
}

impl Console {
    /// Allocates a login console in the container's existing devpts instance.
    ///
    /// # Errors
    /// Returns PTY allocation or terminal configuration errors.
    pub fn open() -> Result<Self> {
        let pty = open_pty(None, None).context("failed to allocate login PTY")?;
        with_stdio(|sources| Self::open_from(sources, Some(pty)))
    }

    /// Uses the monitor's private pair or inherits the caller's PTY ownership.
    ///
    /// # Errors
    /// Returns PTY allocation or terminal configuration errors.
    pub fn open_monitor(private: Option<PtyPair>) -> Result<Self> {
        with_stdio(|sources| Self::open_from(sources, private))
    }

    fn open_from(sources: &[BorrowedFd<'_>], private: Option<PtyPair>) -> Result<Self> {
        let winsize = first_terminal_size(sources).unwrap_or(WindowSize {
            rows: 24,
            columns: 80,
            ..WindowSize::default()
        });
        let PtyPair { master, slave } = match private {
            Some(pair) => pair,
            None => open_owned_pty(None, sources)?,
        };
        set_terminal_size(slave.as_fd(), &winsize).context("failed to size console PTY")?;
        if let Some(settings) = sources.first().and_then(|fd| terminal_settings(*fd).ok()) {
            set_terminal_settings(slave.as_fd(), &settings)
                .context("failed to copy terminal settings to PTY")?;
        }
        Ok(Self {
            slave_path: tty_path(&master)?,
            master,
        })
    }

    /// Opens the console's slave endpoint.
    ///
    /// # Errors
    /// Returns errors when the slave device cannot be opened.
    pub fn open_slave(&self) -> Result<OwnedFd> {
        open_pty_slave(&self.slave_path)
    }
}

fn console_pty_owner(
    sources: &[BorrowedFd<'_>],
    sudo_user_id: Option<&str>,
    sudo_group_id: Option<&str>,
    effective_gid: u32,
) -> Option<(u32, u32)> {
    let tty_owner = sources
        .iter()
        .copied()
        .find(|fd| is_terminal(*fd).unwrap_or(false))
        .and_then(|fd| file_owner(fd).ok());
    let uid = sudo_user_id
        .and_then(|value| value.parse().ok())
        .or({
            #[cfg(target_os = "android")]
            {
                sudo_group_id.and_then(|value| value.parse().ok())
            }
            #[cfg(not(target_os = "android"))]
            {
                None
            }
        })
        .or_else(|| tty_owner.map(|(uid, _)| uid))?;
    let gid = sudo_group_id
        .and_then(|value| value.parse().ok())
        .or_else(|| tty_owner.map(|(_, gid)| gid))
        .unwrap_or(effective_gid);
    Some((uid, gid))
}

fn open_pty_slave(path: &str) -> Result<OwnedFd> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .with_context(|| format!("failed to open PTY slave {path}"))
        .map(Into::into)
}

fn tty_path(master: &OwnedFd) -> Result<String> {
    let number = pty_number(master.as_fd()).context("failed to resolve PTY slave path")?;
    Ok(format!("/dev/pts/{number}"))
}

/// Connects a child session and its stdio to a PTY slave.
///
/// # Errors
/// Returns session, controlling-terminal, or descriptor duplication errors.
pub fn configure_child(slave: &OwnedFd) -> Result<()> {
    setsid().context("failed to create terminal session")?;
    set_controlling_terminal(slave.as_fd()).context("failed to set controlling terminal")?;
    dup_stdio(slave).context("failed to connect console stdio")?;
    Ok(())
}

/// Ignores SIGHUP for an interactive session.
///
/// # Errors
/// Returns errors when installing the signal handler fails.
pub fn ignore_hangup() -> Result<()> {
    set_signal_handler(
        Signal::Hangup,
        SignalHandler::Ignore,
        SignalActionFlags::empty(),
    )
    .context("failed to ignore interactive SIGHUP")?;
    Ok(())
}

/// Sends a PTY descriptor over a Unix socket.
///
/// # Errors
/// Returns descriptor transfer errors.
pub fn send_fd(socket: &OwnedFd, fd: &OwnedFd) -> Result<()> {
    let descriptors = [fd.as_raw_fd()];
    send_fds(socket.as_fd(), &descriptors).context("failed to send interactive PTY")?;
    Ok(())
}

/// Receives a PTY descriptor from a Unix socket.
///
/// # Errors
/// Returns errors for failed transfers or missing descriptors.
pub fn receive_fd(socket: &OwnedFd) -> Result<OwnedFd> {
    receive_fds(socket.as_fd(), 1)
        .context("namespace worker exited before providing an interactive PTY")?
        .into_iter()
        .next()
        .context("helper returned no interactive PTY descriptor")
}

/// Discards background PTY output while waiting for the child.
///
/// # Errors
/// Returns polling, reading, or process wait errors.
pub fn drain(master: &OwnedFd, child: i32) -> Result<WaitStatus> {
    drain_with_check(master, child, &|| Ok(()))
}

/// Drains output while checking the monitor owner's lifetime each poll.
/// # Errors
/// Returns polling, reading, process wait, or lifetime check errors.
pub fn drain_with_check(
    master: &OwnedFd,
    child: i32,
    check: &dyn Fn() -> Result<()>,
) -> Result<WaitStatus> {
    drain_background(master, child, check, None)
}

/// Forwards background console output to the API while supervising the child.
/// # Errors
/// Returns polling, reading, process wait, or lifetime check errors.
pub fn log_background(
    master: &OwnedFd,
    child: i32,
    name: &str,
    check: &dyn Fn() -> Result<()>,
) -> Result<WaitStatus> {
    drain_background(master, child, check, ConsoleLog::for_container(name))
}

fn drain_background(
    master: &OwnedFd,
    child: i32,
    check: &dyn Fn() -> Result<()>,
    mut log: Option<ConsoleLog>,
) -> Result<WaitStatus> {
    set_nonblocking(master.as_fd()).context("failed to set PTY nonblocking")?;
    let mut buffer = [0_u8; 16 * 1024];
    let mut child_status = None;
    loop {
        if child_status.is_none() {
            check()?;
        }
        let ready = child_status.is_some()
            || poll_terminal(master.as_fd(), master.as_fd(), false, false)?.0;
        let length = if ready {
            match read(master, &mut buffer) {
                Ok(length) => length,
                Err(error) if is_interrupted(&error) => continue,
                Err(error) if is_would_block(&error) || is_io_error(&error) => 0,
                Err(error) => return Err(error).context("failed to drain background PTY"),
            }
        } else {
            0
        };
        if let Some(writer) = &mut log {
            let result = if length == 0 {
                writer.flush()
            } else {
                writer.append(&buffer[..length])
            };
            if let Err(error) = result {
                tracing::warn!(%error, child, "container log write failed, continuing to drain console");
                log = None;
            }
        }
        if let Some(status) = child_status {
            if length == 0 {
                return Ok(status);
            }
        } else {
            match waitpid(child, true) {
                Ok(WaitStatus::StillAlive) => {}
                Ok(status) => child_status = Some(status),
                Err(error) if is_interrupted(&error) => {}
                Err(error) => return Err(error).context("failed waiting for generation worker"),
            }
        }
    }
}

/// Proxies interactive terminal I/O and optionally delegates shutdown requests.
///
/// # Errors
/// Returns terminal, signal forwarding, shutdown callback, or process wait errors.
pub fn proxy(
    master: &OwnedFd,
    child: i32,
    shutdown_target: Option<(&ProcessHandle, &dyn Fn() -> Result<()>)>,
) -> Result<WaitStatus> {
    proxy_with_check(master, child, shutdown_target, &|| Ok(()))
}

/// Proxies a foreground console while checking its monitor owner's lifetime.
/// # Errors
/// Returns terminal I/O, process wait, shutdown, or lifetime check errors.
pub fn proxy_with_check(
    master: &OwnedFd,
    child: i32,
    shutdown_target: Option<(&ProcessHandle, &dyn Fn() -> Result<()>)>,
    check: &dyn Fn() -> Result<()>,
) -> Result<WaitStatus> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    let stderr = std::io::stderr();
    let raw_terminal = RawTerminal::enable(stdin.as_fd())?;
    let _signal_forwarding = shutdown_target
        .map(|_| ForwardSignals::install())
        .transpose()?;
    let mut stdin_open = true;
    let mut child_status = None;
    let mut quiet_polls_after_exit = 0_u8;
    let mut buffer = [0_u8; 16 * 1024];
    let mut pending_input = Vec::new();
    set_nonblocking(master.as_fd()).context("failed to set PTY nonblocking")?;
    loop {
        check()?;
        if let Some((target, _)) = shutdown_target {
            let signal = FORWARDED_SIGNAL.swap(0, Ordering::Relaxed);
            if let Some(signal) = SignalNumber::new(signal) {
                target
                    .send_signal(signal)
                    .context("failed to forward foreground signal")?;
            }
        }
        sync_terminal_size(
            &[stdin.as_fd(), stdout.as_fd(), stderr.as_fd()],
            master.as_fd(),
        )?;
        let (output_ready, read_input, write_ready) = poll_terminal(
            master.as_fd(),
            stdin.as_fd(),
            stdin_open,
            !pending_input.is_empty(),
        )?;

        if output_ready {
            match read(master, &mut buffer) {
                Ok(0) => {
                    if let Some(status) = child_status {
                        stdout.flush()?;
                        return Ok(status);
                    }
                }
                Err(error) if is_io_error(&error) => {
                    if let Some(status) = child_status {
                        stdout.flush()?;
                        return Ok(status);
                    }
                }
                Ok(length) => {
                    stdout.write_all(&buffer[..length])?;
                    stdout.flush()?;
                }
                Err(error) if is_interrupted(&error) || is_would_block(&error) => {}
                Err(error) => return Err(error).context("failed to read PTY output"),
            }
        }
        if read_input {
            match read(&stdin, &mut buffer) {
                // A disconnected login PTY has no future input. Return through
                // the runtime's session termination and reaping path.
                Ok(0) if raw_terminal.original.is_some() && shutdown_target.is_none() => {
                    return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe).into());
                }
                Ok(0) => stdin_open = false,
                Ok(length) => {
                    pending_input.extend_from_slice(proxy_input(
                        &buffer[..length],
                        shutdown_target.map(|(_, shutdown)| shutdown),
                    )?);
                }
                Err(error) if is_interrupted(&error) || is_would_block(&error) => {}
                Err(error) => return Err(error).context("failed to read terminal input"),
            }
        }
        if write_ready && !pending_input.is_empty() {
            match write(master, &pending_input) {
                Ok(length) => {
                    pending_input.drain(..length);
                }
                Err(error) if is_interrupted(&error) || is_would_block(&error) => {}
                Err(error) => return Err(error).context("failed to write PTY input"),
            }
        }
        if child_status.is_none() {
            match waitpid(child, true)? {
                WaitStatus::StillAlive => {}
                status => child_status = Some(status),
            }
        }
        if let Some(status) = child_status {
            if output_ready {
                quiet_polls_after_exit = 0;
            } else {
                quiet_polls_after_exit += 1;
                if quiet_polls_after_exit >= 2 {
                    stdout.flush()?;
                    return Ok(status);
                }
            }
        }
    }
}

fn proxy_input<'a>(input: &'a [u8], shutdown: Option<&dyn Fn() -> Result<()>>) -> Result<&'a [u8]> {
    if let Some(shutdown) = shutdown
        && let Some(remaining) = input.strip_prefix(&[0x1b, 0x11])
    {
        shutdown().context("failed to request foreground shutdown")?;
        return Ok(remaining);
    }
    Ok(input)
}

fn poll_terminal(
    master: BorrowedFd<'_>,
    stdin: BorrowedFd<'_>,
    stdin_open: bool,
    write_pending: bool,
) -> Result<(bool, bool, bool)> {
    let output_events = if write_pending {
        PollEvents::READABLE | PollEvents::WRITABLE
    } else {
        PollEvents::READABLE
    };
    let input_events = if stdin_open {
        PollEvents::READABLE
    } else {
        PollEvents::empty()
    };
    loop {
        match poll([(master, output_events), (stdin, input_events)], 100) {
            Ok([output, input]) => {
                return Ok((
                    output
                        .intersects(PollEvents::READABLE | PollEvents::HANGUP | PollEvents::ERROR),
                    stdin_open && input.intersects(PollEvents::READABLE | PollEvents::HANGUP),
                    output.contains(PollEvents::WRITABLE),
                ));
            }
            Err(error) if is_interrupted(&error) => {}
            Err(error) => return Err(error).context("failed to poll terminal proxy"),
        }
    }
}

struct RawTerminal {
    original: Option<TerminalSettings>,
}

impl RawTerminal {
    fn enable(fd: std::os::fd::BorrowedFd<'_>) -> Result<Self> {
        if !is_terminal(fd)? {
            return Ok(Self { original: None });
        }
        let original = terminal_settings(fd)?;
        let mut raw = original.clone();
        make_raw(&mut raw);
        set_terminal_settings(fd, &raw)?;
        Ok(Self {
            original: Some(original),
        })
    }
}

impl Drop for RawTerminal {
    fn drop(&mut self) {
        if let Some(original) = &self.original {
            let _ = set_terminal_settings(std::io::stdin().as_fd(), original);
        }
    }
}

struct ForwardSignals;

impl ForwardSignals {
    fn install() -> Result<Self> {
        extern "C" fn record(signal: i32) {
            FORWARDED_SIGNAL.store(signal, Ordering::Relaxed);
        }

        for signal in [Signal::Interrupt, Signal::Terminate] {
            set_signal_handler(
                signal,
                SignalHandler::Handler(record),
                SignalActionFlags::RESTART,
            )
            .with_context(|| format!("failed to capture foreground signal {signal}"))?;
        }
        Ok(Self)
    }
}

impl Drop for ForwardSignals {
    fn drop(&mut self) {
        for signal in [Signal::Interrupt, Signal::Terminate] {
            let _ = set_signal_handler(signal, SignalHandler::Ignore, SignalActionFlags::empty());
        }
    }
}

fn first_terminal_size(sources: &[BorrowedFd<'_>]) -> Option<WindowSize> {
    sources.iter().find_map(|fd| {
        terminal_size(*fd)
            .ok()
            .filter(|size| size.rows > 0 && size.columns > 0)
    })
}

fn sync_terminal_size(sources: &[BorrowedFd<'_>], target: BorrowedFd<'_>) -> Result<()> {
    if let Some(size) = first_terminal_size(sources) {
        set_terminal_size(target, &size).context("failed to resize PTY")?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/terminal/tests.rs"]
mod tests;
