// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::process::Command;

use super::*;

#[test]
fn background_console_inherits_tty_before_detaching_stdio() {
    use kurumi_containerd_abi::fs::file_owner;
    use kurumi_containerd_abi::process::effective_uid;
    use kurumi_containerd_abi::terminal::{WindowSize, is_terminal, open_pty, terminal_size};

    const CHILD: &str = "KURUMI_BACKGROUND_CONSOLE_TEST";
    if std::env::var_os(CHILD).is_some() {
        let owner = file_owner(io::stdin().as_fd()).unwrap();
        let console = open_monitor_console(false).unwrap();
        let slave = console.open_slave().unwrap();
        assert_eq!(file_owner(slave.as_fd()).unwrap(), owner);
        assert_eq!(terminal_size(slave.as_fd()).unwrap().rows, 37);
        assert!(!is_terminal(io::stdin().as_fd()).unwrap());
        return;
    }

    // Redirect only the subprocess's stdio, never the parallel test runner's.
    let size = WindowSize {
        rows: 37,
        columns: 91,
        ..WindowSize::default()
    };
    let owner = (effective_uid() == 0).then_some((12_345, 12_346));
    let tty = open_pty(Some(&size), owner).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "runtime::supervisor::tests::background_console_inherits_tty_before_detaching_stdio",
        ])
        .env(CHILD, "1")
        .stdin(tty.slave)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
#[allow(clippy::zombie_processes)] // Reaped through helper process::waitpid below.
fn recognizes_only_namespace_reboot_signal() {
    let child = Command::new("sh")
        .args(["-c", "kill -HUP $$"])
        .spawn()
        .unwrap();
    let pid = i32::try_from(child.id()).unwrap();
    assert!(is_reboot_status(waitpid(pid, false).unwrap()));

    let pid = 42;
    assert!(!is_reboot_status(WaitStatus::Exited(pid, 0)));
    assert!(!is_reboot_status(WaitStatus::Exited(pid, 249)));
}

#[test]
#[allow(clippy::zombie_processes)] // Reaped through helper process::waitpid below.
fn generation_report_preserves_init_exit_and_signal_identity() {
    for command in ["exit 0", "exit 137", "kill -KILL $$", "kill -HUP $$"] {
        let child = Command::new("sh").args(["-c", command]).spawn().unwrap();
        let pid = i32::try_from(child.id()).unwrap();
        let init_status = waitpid_retry(pid).unwrap();
        let (reader, writer) = kurumi_containerd_abi::process::pipe().unwrap();
        write_generation_status(&writer, init_status).unwrap();
        drop(writer);
        let worker_status = WaitStatus::Exited(42, wait_status_code(init_status));
        let received = read_generation_status(&reader, pid, worker_status).unwrap();
        assert_eq!(received, init_status);
        match command {
            "exit 137" => assert_eq!(received, WaitStatus::Exited(pid, 137)),
            "kill -KILL $$" => {
                assert_eq!(
                    received,
                    WaitStatus::Signaled(pid, Signal::Kill.into(), false)
                );
            }
            "kill -HUP $$" => assert!(is_reboot_status(received)),
            _ => assert_eq!(received, WaitStatus::Exited(pid, 0)),
        }
    }
    let (reader, writer) = kurumi_containerd_abi::process::pipe().unwrap();
    let status = WaitStatus::Signaled(43, Signal::Quit.into(), true);
    write_generation_status(&writer, status).unwrap();
    drop(writer);
    assert_eq!(
        read_generation_status(
            &reader,
            43,
            WaitStatus::Exited(42, wait_status_code(status))
        )
        .unwrap(),
        status
    );
}

#[test]
fn generation_report_rejects_truncated_or_invalid_results() {
    for payload in [b"".as_slice(), b"E", b"E\0\0", b"E\0\0\0"] {
        let (reader, writer) = kurumi_containerd_abi::process::pipe().unwrap();
        write(&writer, payload).unwrap();
        drop(writer);
        let error = read_generation_status(&reader, 43, WaitStatus::Exited(42, 0))
            .unwrap_err()
            .to_string();
        assert!(error.contains("without a verified init result"), "{error}");
    }
    for (kind, value) in [
        (b'R', 0_i32),
        (b'E', 256),
        (b'E', -1),
        (b'S', 0),
        (b'C', i32::MAX),
    ] {
        let (reader, writer) = kurumi_containerd_abi::process::pipe().unwrap();
        let mut payload = [kind; 5];
        payload[1..].copy_from_slice(&value.to_ne_bytes());
        write(&writer, &payload).unwrap();
        drop(writer);
        assert!(read_generation_status(&reader, 43, WaitStatus::Exited(42, 0)).is_err());
    }
}

#[test]
fn generation_report_does_not_hide_worker_failures() {
    for worker_status in [
        WaitStatus::Exited(42, 125),
        WaitStatus::Signaled(42, Signal::Kill.into(), false),
    ] {
        let (reader, writer) = kurumi_containerd_abi::process::pipe().unwrap();
        write_generation_status(&writer, WaitStatus::Exited(43, 0)).unwrap();
        drop(writer);
        assert!(read_generation_status(&reader, 43, worker_status).is_err());
    }
}
