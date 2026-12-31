// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use kurumidroid_abi::terminal::socket_pair;

use super::*;

#[test]
fn terminal_poll_preserves_interests_and_hangup() {
    let (master, output) = socket_pair().unwrap();
    let (input, stdin) = socket_pair().unwrap();
    write(&input, b"input").unwrap();

    assert_eq!(
        poll_terminal(master.as_fd(), stdin.as_fd(), true, true).unwrap(),
        (false, true, true)
    );
    assert_eq!(
        poll_terminal(master.as_fd(), stdin.as_fd(), false, true).unwrap(),
        (false, false, true)
    );
    drop(output);
    assert_eq!(
        poll_terminal(master.as_fd(), stdin.as_fd(), false, false).unwrap(),
        (true, false, false)
    );
}

#[test]
fn proxy_input_delegates_shutdown_and_preserves_input() {
    let calls = std::cell::Cell::new(0);
    let shutdown = || {
        calls.set(calls.get() + 1);
        Ok(())
    };
    assert_eq!(
        proxy_input(b"\x1b\x11rest", Some(&shutdown)).unwrap(),
        b"rest"
    );
    assert_eq!(
        proxy_input(b"ordinary", Some(&shutdown)).unwrap(),
        b"ordinary"
    );
    assert_eq!(proxy_input(b"\x1b", Some(&shutdown)).unwrap(), b"\x1b");
    assert_eq!(proxy_input(b"\x1b\x11", None).unwrap(), b"\x1b\x11");
    assert_eq!(calls.get(), 1);
    let failure = || Err(std::io::Error::other("shutdown failed").into());
    assert!(proxy_input(b"\x1b\x11", Some(&failure)).is_err());
}

#[test]
fn allocates_terminal_pair() {
    let console = Console::open().expect("PTY allocation should work");
    let slave = console.open_slave().expect("PTY slave should reopen");
    assert!(is_terminal(console.master.as_fd()).unwrap());
    assert!(is_terminal(slave.as_fd()).unwrap());
}

#[test]
fn sudo_uid_overrides_tty_owner_and_sudo_gid_overrides_tty_group() {
    let pty = open_pty(None, None).unwrap();
    let tty_owner = file_owner(pty.slave.as_fd()).unwrap();
    let sources = [pty.slave.as_fd()];
    assert_eq!(
        console_pty_owner(&sources, Some("23456"), Some("23457"), 123),
        Some((23_456, 23_457))
    );
    assert_eq!(
        console_pty_owner(&sources, Some("23456"), None, 123),
        Some((23_456, tty_owner.1))
    );
    assert_eq!(
        console_pty_owner(&sources, Some("invalid"), None, 123),
        Some(tty_owner)
    );
}

#[cfg(target_os = "android")]
#[test]
fn android_sudo_gid_supplies_missing_sudo_uid() {
    assert_eq!(
        console_pty_owner(&[], None, Some("23456"), 123),
        Some((23_456, 23_456))
    );
}

#[test]
fn sudo_uid_selects_owner_without_a_tty() {
    assert_eq!(
        console_pty_owner(&[], Some("23456"), None, 123),
        Some((23_456, 123))
    );
    assert_eq!(console_pty_owner(&[], None, None, 123), None);
    assert_eq!(console_pty_owner(&[], Some("invalid"), None, 123), None);
}

#[test]
fn redirected_console_uses_sudo_uid_without_a_tty() {
    use std::os::unix::fs::MetadataExt;

    let default_pty = open_pty(None, None).unwrap();
    let default_owner = file_owner(default_pty.slave.as_fd()).unwrap();
    let expected_owner = if effective_uid() == 0 {
        std::env::var("SUDO_UID")
            .ok()
            .and_then(|uid| uid.parse().ok())
            .map_or(default_owner, |uid| (uid, default_owner.1))
    } else {
        default_owner
    };
    let null = std::fs::File::open("/dev/null").unwrap();
    let console = Console::open_from(&[null.as_fd(); 3], None).unwrap();
    let metadata = std::fs::metadata(&console.slave_path).unwrap();
    assert_eq!((metadata.uid(), metadata.gid()), expected_owner);
    assert_eq!(metadata.mode() & 0o777, PTY_MODE);
}

#[test]
fn private_console_keeps_its_pair_and_copies_the_callers_size() {
    let size = WindowSize {
        rows: 37,
        columns: 91,
        ..WindowSize::default()
    };
    let owner = (effective_uid() == 0).then_some((12_345, 12_346));
    let caller = open_pty(Some(&size), owner).unwrap();
    let private = open_pty(None, None).unwrap();
    let expected_owner = file_owner(private.slave.as_fd()).unwrap();
    let expected_number = pty_number(private.master.as_fd()).unwrap();
    let console = Console::open_from(&[caller.slave.as_fd()], Some(private)).unwrap();
    let slave = console.open_slave().unwrap();
    assert_eq!(pty_number(console.master.as_fd()).unwrap(), expected_number);
    assert_eq!(file_owner(slave.as_fd()).unwrap(), expected_owner);
    let actual = terminal_size(slave.as_fd()).unwrap();
    assert_eq!((actual.rows, actual.columns), (37, 91));
}

#[test]
fn console_inherits_first_tty_owner_independently_of_size() {
    let null = std::fs::File::open("/dev/null").unwrap();
    let owner = (effective_uid() == 0).then_some((12_345, 12_346));
    let first = open_pty(None, owner).unwrap();
    let second = open_pty(None, None).unwrap();
    let expected = file_owner(first.slave.as_fd()).unwrap();
    assert_eq!(expected.0, owner.map_or_else(effective_uid, |ids| ids.0));
    for sources in [
        [first.slave.as_fd(), second.slave.as_fd(), null.as_fd()],
        [null.as_fd(), first.slave.as_fd(), second.slave.as_fd()],
        [null.as_fd(), null.as_fd(), first.slave.as_fd()],
    ] {
        let console = Console::open_from(&sources, None).unwrap();
        let slave = console.open_slave().unwrap();
        assert_eq!(file_owner(slave.as_fd()).unwrap(), expected);
    }
}

#[test]
fn transfers_terminal_descriptor() {
    let (sender, receiver) = socket_pair().unwrap();
    let console = Console::open().unwrap();
    send_fd(&sender, &console.master).unwrap();
    let transferred = receive_fd(&receiver).unwrap();
    assert!(is_terminal(transferred.as_fd()).unwrap());
}

#[test]
fn console_and_sync_use_first_valid_terminal_size() {
    let null = std::fs::File::open("/dev/null").unwrap();
    let first = open_pty(None, None).unwrap();
    let second = open_pty(
        Some(&WindowSize {
            rows: 31,
            columns: 97,
            x_pixels: 970,
            y_pixels: 310,
        }),
        None,
    )
    .unwrap();
    let third = open_pty(
        Some(&WindowSize {
            rows: 42,
            columns: 120,
            ..WindowSize::default()
        }),
        None,
    )
    .unwrap();
    let sources = [
        first.slave.as_fd(),
        second.slave.as_fd(),
        third.slave.as_fd(),
    ];
    let console = Console::open_from(&sources, None).unwrap();
    let size = terminal_size(console.master.as_fd()).unwrap();
    assert_eq!(
        (size.rows, size.columns, size.x_pixels, size.y_pixels),
        (31, 97, 970, 310)
    );

    sync_terminal_size(
        &[null.as_fd(), first.slave.as_fd(), third.slave.as_fd()],
        console.master.as_fd(),
    )
    .unwrap();
    let size = terminal_size(console.master.as_fd()).unwrap();
    assert_eq!((size.rows, size.columns), (42, 120));
    sync_terminal_size(&[null.as_fd()], console.master.as_fd()).unwrap();
    let size = terminal_size(console.master.as_fd()).unwrap();
    assert_eq!((size.rows, size.columns), (42, 120));
}

#[test]
fn console_defaults_when_source_has_no_valid_size() {
    let source = open_pty(None, None).unwrap();
    let null = std::fs::File::open("/dev/null").unwrap();
    for fd in [source.slave.as_fd(), null.as_fd()] {
        let console = Console::open_from(&[fd], None).unwrap();
        let size = terminal_size(console.master.as_fd()).unwrap();
        assert_eq!((size.rows, size.columns), (24, 80));
    }
}

#[test]
fn sync_preserves_size_when_source_is_invalid() {
    let source = open_pty(None, None).unwrap();
    let target = open_pty(
        Some(&WindowSize {
            rows: 31,
            columns: 97,
            ..WindowSize::default()
        }),
        None,
    )
    .unwrap();
    for (rows, columns) in [(0, 0), (0, 97), (31, 0)] {
        set_terminal_size(
            source.slave.as_fd(),
            &WindowSize {
                rows,
                columns,
                ..WindowSize::default()
            },
        )
        .unwrap();
        sync_terminal_size(&[source.slave.as_fd()], target.master.as_fd()).unwrap();
        let size = terminal_size(target.slave.as_fd()).unwrap();
        assert_eq!((size.rows, size.columns), (31, 97));
    }
}

#[test]
fn copies_source_terminal_settings() {
    let source = open_pty(None, None).unwrap();
    let mut settings = terminal_settings(source.slave.as_fd()).unwrap();
    make_raw(&mut settings);
    set_terminal_settings(source.slave.as_fd(), &settings).unwrap();

    let console = Console::open_from(&[source.slave.as_fd()], None).unwrap();
    let slave = console.open_slave().unwrap();
    write(&console.master, b"x").unwrap();

    assert!(
        poll_terminal(slave.as_fd(), source.master.as_fd(), false, false)
            .unwrap()
            .0
    );
}
