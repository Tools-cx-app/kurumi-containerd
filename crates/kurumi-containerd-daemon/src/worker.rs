// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use kurumi_containerd_abi::process::{ForkResult, WaitStatus, fork, setsid, waitpid};
use kurumi_containerd_abi::signal::{Signal, kill_process_group};
use kurumi_containerd_abi::terminal::{PollEvents, poll};
use kurumi_containerd_error::{ErrorContext as _, Result, ensure};

use crate::{Response, read_frame, write_frame};

/// Supervises a job in its own session. Only this process retains the client and
/// daemon control connections; descendants cannot hide either peer's departure.
#[allow(unsafe_code)]
pub(crate) fn supervise(
    client: UnixStream,
    shutdown: UnixStream,
    execute: impl FnOnce() -> Result<Response>,
    cancellable: bool,
) -> Result<(UnixStream, Response)> {
    let (mut result, mut sender) = UnixStream::pair()?;
    result.set_read_timeout(Some(Duration::from_secs(2)))?;
    // SAFETY: the daemon request supervisor is single-threaded. The child owns
    // its job and exits directly after publishing its result.
    match unsafe { fork() }? {
        ForkResult::Child => {
            drop(result);
            drop(client);
            drop(shutdown);
            let response = (|| {
                setsid()?;
                // Acknowledge group creation before the supervisor can signal it.
                sender.write_all(b"R")?;
                execute()
            })()
            .unwrap_or_else(|error| Response::Error(format!("{error:#}")));
            let _ = write_frame(&sender, &response);
            std::process::exit(0);
        }
        ForkResult::Parent { child } => {
            drop(sender);
            let mut ready = [0];
            let ready = result.read_exact(&mut ready).map(|()| ready == *b"R");
            if !matches!(ready, Ok(true)) {
                // Before readiness there is no group to address. The child is
                // still ours and has not been reaped, so its PID cannot recycle.
                let _ = kurumi_containerd_abi::signal::kill(child, Signal::Kill);
                reap(child)?;
                return Err(io::Error::other("request worker did not create its session").into());
            }
            let (response, cancelled) = monitor(&client, &shutdown, &result, child, cancellable)
                .unwrap_or_else(|error| (Response::Error(format!("{error:#}")), true));
            if cancelled {
                // Also clean up on protocol/poll failures. Keep the group leader
                // unreaped until the final group signal to prevent PGID reuse.
                finish(child)?;
            } else {
                // Successful commands may intentionally launch background work.
                reap(child)?;
            }
            Ok((client, response))
        }
    }
}

fn monitor(
    mut client: &UnixStream,
    shutdown: &UnixStream,
    result: &UnixStream,
    child: i32,
    cancellable: bool,
) -> Result<(Response, bool)> {
    let mut cancellation: Option<(Instant, Signal)> = None;
    loop {
        if let Some((started, signal)) = cancellation {
            if started.elapsed() >= Duration::from_secs(1) {
                let response = if cancellable {
                    Response::Status(128 + signal.raw())
                } else {
                    Response::Error("daemon shutdown cancelled the request".to_owned())
                };
                return Ok((response, true));
            }
            // Peers may already be closed, so polling their HUP again would
            // spin throughout the grace period.
            match poll([], 100) {
                Err(error) if error.kind() != io::ErrorKind::Interrupted => {
                    return Err(error.into());
                }
                _ => continue,
            }
        }
        let events = match poll(
            [
                (
                    if cancellable {
                        client.as_fd()
                    } else {
                        result.as_fd()
                    },
                    PollEvents::READABLE,
                ),
                (shutdown.as_fd(), PollEvents::READABLE),
                (result.as_fd(), PollEvents::READABLE),
            ],
            100,
        ) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if cancellation.is_none() {
            let gone = PollEvents::READABLE | PollEvents::HANGUP | PollEvents::ERROR;
            let signal = if events[1].intersects(gone) {
                Some(Signal::Terminate)
            } else if cancellable && events[0].intersects(gone) {
                let mut signal = [0];
                match client.read(&mut signal) {
                    Ok(1) if signal[0] == u8::try_from(Signal::Interrupt.raw())? => {
                        Some(Signal::Interrupt)
                    }
                    _ => Some(Signal::Terminate),
                }
            } else {
                None
            };
            if let Some(signal) = signal {
                let _ = kill_process_group(child, signal);
                cancellation = Some((Instant::now(), signal));
            }
        }
        if cancellation.is_none() && events[2].intersects(PollEvents::READABLE | PollEvents::HANGUP)
        {
            return read_frame(result)
                .map(|response| (response, false))
                .context("request worker did not return a response");
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/worker/tests.rs"]
mod tests;

fn reap(child: i32) -> Result<()> {
    loop {
        match waitpid(child, false) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => {
                ensure!(
                    matches!(result?, WaitStatus::Exited(..) | WaitStatus::Signaled(..)),
                    "request worker did not exit"
                );
                return Ok(());
            }
        }
    }
}

fn finish(child: i32) -> Result<()> {
    let _ = kill_process_group(child, Signal::Kill);
    reap(child)
}
