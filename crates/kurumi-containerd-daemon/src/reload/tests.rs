// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::process::Command;

use super::*;

#[test]
fn slots_reject_missing_duplicate_and_wrong_socket_types() {
    let (a, _b) = UnixStream::pair().unwrap();
    let a = File::from(OwnedFd::from(a));
    let mut slots = Slots(BTreeMap::from([(7, &a), (8, &a)]));
    assert!(slots.take(9).is_err());
    slots.socket(7, UnixSocketKind::Stream).unwrap();
    assert!(slots.take(7).is_err());
    assert!(slots.datagram(8).is_err());
}

#[cfg(target_os = "android")]
#[test]
fn binder_takeover_rejects_reaped_or_disconnected_frontends_without_draining_requests() {
    use std::io::{Read as _, Write as _};

    assert!(check_binder(&[]).is_err());
    let (control, mut frontend) = UnixStream::pair().unwrap();
    let mut workers = [Worker {
        role: Role::Binder,
        pid: current_pid(),
        control,
    }];
    frontend.write_all(b"P").unwrap();
    check_binder(&workers).unwrap();
    drop(frontend);
    assert!(check_binder(&workers).is_err());
    let mut marker = [0];
    workers[0].control.read_exact(&mut marker).unwrap();
    assert_eq!(marker, *b"P");
}

#[test]
fn all_protocol_dimensions_are_pinned_across_generations() {
    let protocol = serde_json::to_value(Protocol::current()).unwrap();
    for field in [
        "format",
        "version",
        "platform",
        "state",
        "host",
        "frontend",
        "servicectl",
    ] {
        let mut value = protocol.clone();
        value[field] = match field {
            "format" | "platform" => serde_json::json!("other"),
            "servicectl" => serde_json::json!(!handoff::SERVICECTL),
            _ => serde_json::json!(2),
        };
        assert!(serde_json::from_value::<Protocol>(value).unwrap() != Protocol::current());
    }
}

#[test]
fn timed_out_probe_is_killed_and_reaped() {
    let mut child = Command::new("sleep").arg("30").spawn().unwrap();
    let pid = i32::try_from(child.id()).unwrap();
    assert!(
        wait_probe(pid, Duration::ZERO)
            .unwrap_err()
            .to_string()
            .contains("timed out")
    );
    assert!(waitpid(pid, true).is_err());
    assert!(child.wait().is_err());
}

#[test]
fn invalid_installations_never_use_path_search_or_symlinks() {
    assert!(open_target(Path::new("kurumi-containerd")).is_err());
    assert!(open_target(Path::new("/proc/self/exe")).is_err());
    assert!(open_target(Path::new("/tmp/kurumi-containerd")).is_err());
    assert!(trusted_image(&File::open("/dev/null").unwrap()).is_err());
}

#[test]
fn control_operations_cannot_use_a_worker_or_autostart() {
    let request = crate::Request {
        config: None,
        operation: crate::Operation::DaemonStatus,
    };
    let client = crate::Client::new(Path::new("/nonexistent"), false);
    assert!(
        client
            .request(&request)
            .unwrap_err()
            .to_string()
            .contains("autostart")
    );
    assert!(Service::default().prepare(request).is_err());
}
