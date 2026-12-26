// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use super::*;
use kurumi_containerd_host::process::ProcessHandle;
use std::io::BufRead as _;
use std::process::{Command, Stdio};

// Exercise cancellation with ordinary subprocesses. Only production's
// single-threaded daemon calls fork; the test harness uses Command::spawn.
#[expect(
    clippy::zombie_processes,
    reason = "finish() reaps the child through the ABI waitpid wrapper"
)]
fn cancellation(signal: Option<Signal>, daemon_exit: bool) {
    let mut child = Command::new("setsid")
        .args([
            "sh",
            "-c",
            "trap '' INT TERM; sleep 60 & printf '%s\\n' \"$!\"; wait",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    let descendant = ProcessHandle::open(ready.trim().parse().unwrap()).unwrap();
    let pid = i32::try_from(child.id()).unwrap();
    let (mut caller, client) = UnixStream::pair().unwrap();
    let (owner, shutdown) = UnixStream::pair().unwrap();
    let (_sender, result) = UnixStream::pair().unwrap();
    if daemon_exit {
        drop(owner);
    } else if let Some(signal) = signal {
        caller
            .write_all(&[u8::try_from(signal.raw()).unwrap()])
            .unwrap();
    } else {
        drop(caller);
    }
    let expected = signal.unwrap_or(Signal::Terminate);
    let (response, cancelled) = monitor(&client, &shutdown, &result, pid, !daemon_exit).unwrap();
    assert!(cancelled);
    // Use production cleanup and check the stubborn descendant too.
    finish(pid).unwrap();
    assert!(descendant.wait_for_exit(Duration::from_secs(2)).unwrap());
    if daemon_exit {
        assert!(matches!(response, Response::Error(_)));
    } else {
        assert!(matches!(response, Response::Status(code) if code == 128 + expected.raw()));
    }
}

#[test]
fn interrupt_cancels_command() {
    cancellation(Some(Signal::Interrupt), false);
}

#[test]
fn client_disconnect_cancels_command() {
    cancellation(None, false);
}

#[test]
fn daemon_shutdown_cancels_noninteractive_job() {
    cancellation(None, true);
}

#[test]
fn ordinary_response_is_preserved() {
    let (_caller, client) = UnixStream::pair().unwrap();
    let (_owner, shutdown) = UnixStream::pair().unwrap();
    let (sender, result) = UnixStream::pair().unwrap();
    write_frame(sender, &Response::Status(23)).unwrap();
    assert!(matches!(
        monitor(&client, &shutdown, &result, 1, false).unwrap(),
        (Response::Status(23), false)
    ));
}
