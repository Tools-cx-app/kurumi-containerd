// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use super::*;
use crate::{Operation, Request, Response, write_frame};

#[test]
fn accepts_only_identified_kernel_root_callers() {
    let kernel = |uid, pid| {
        root_caller(Some(&Caller::Kernel {
            uid,
            pid,
            sid: None,
        }))
    };
    assert_eq!(kernel(0, 42).unwrap(), 42);
    assert!(kernel(2000, 42).is_err());
    assert!(kernel(0, 0).is_err());
    assert!(root_caller(Some(&Caller::InProcess { uid: 0, pid: 42 })).is_err());
    assert!(root_caller(None).is_err());
}

#[test]
fn identity_accepts_only_the_first_valid_root_confirmation() {
    let identity = Identity::default();
    let callback = identity.clone();
    let root = Caller::Kernel {
        uid: 0,
        pid: 42,
        sid: None,
    };
    assert!(callback.confirm_from(None, 10).is_err());
    assert!(callback.confirm_from(Some(&root), 1).is_err());
    assert!(identity.0.load().is_none());
    callback.confirm_from(Some(&root), 10).unwrap();
    assert!(callback.confirm_from(Some(&root), 11).is_err());
    assert_eq!(identity.0.load().as_deref(), Some(&10));
}

#[test]
fn legacy_binder_descriptor_differs_from_current_and_uses_same_identity_type() {
    assert_eq!(ENDPOINT, "kurumidroid");
    assert_eq!(LEGACY_ENDPOINT, "kurumi.containerd");
    let _legacy_binder = legacy::BnIdentity::new_binder(Identity::default());
}

fn payload(attach_stdio: bool) -> ParcelFileDescriptor {
    let mut file = anonymous_memory_file("request").unwrap();
    let request = Request {
        config: None,
        operation: Operation::Run {
            command: vec!["x".repeat(2 * 1024 * 1024)],
        },
    };
    WireRequestRef {
        request: Some(&request),
        client_log: "command started\n",
        attach_stdio,
    }
    .write(&mut file)
    .unwrap();
    file.rewind().unwrap();
    file.into()
}

#[test]
fn hands_off_large_requests_stdio_and_duplex_replies() {
    let (listener, control) = UnixStream::pair().unwrap();
    let stdio = [1, 2, 3].map(|marker| {
        let mut file = anonymous_memory_file("stdio").unwrap();
        file.write_all(&[marker]).unwrap();
        file.rewind().unwrap();
        ParcelFileDescriptor::from(file)
    });
    let mut client = forward(control.as_fd(), 42, &payload(true), &stdio).unwrap();
    drop(stdio);
    let (mut worker, pid) = accept(&listener).unwrap().unwrap();
    assert_eq!(pid, Some(42));
    let (wire, received) = read_request(&worker).unwrap();
    assert_eq!(wire.client_log, "command started\n");
    assert!(
        matches!(wire.request.unwrap().operation, Operation::Run { command } if command[0].len() == 2 * 1024 * 1024)
    );
    assert_eq!(received.len(), 3);
    for (descriptor, marker) in received.into_iter().zip([1, 2, 3]) {
        let mut byte = [0];
        File::from(descriptor).read_exact(&mut byte).unwrap();
        assert_eq!(byte, [marker]);
    }
    client.write_all(&[2]).unwrap();
    let mut signal = [0];
    worker.read_exact(&mut signal).unwrap();
    assert_eq!(signal, [2]);
    write_frame(worker, &Response::Status(130)).unwrap();
    assert!(matches!(read_frame(client).unwrap(), Response::Status(130)));
}

#[test]
fn rejects_incomplete_stdio_and_oversized_files() {
    let (listener, control) = UnixStream::pair().unwrap();
    let file = payload(true);
    assert!(forward(control.as_fd(), 42, &file, std::slice::from_ref(&file)).is_err());
    let _client = forward(control.as_fd(), 42, &file, &[]).unwrap();
    let (worker, _) = accept(&listener).unwrap().unwrap();
    assert!(read_request(&worker).is_err());

    let oversized = anonymous_memory_file("oversized").unwrap();
    oversized.set_len((MAX_FRAME + 5) as u64).unwrap();
    let _client = forward(control.as_fd(), 42, &oversized.into(), &[]).unwrap();
    let (worker, _) = accept(&listener).unwrap().unwrap();
    assert!(read_request(&worker).is_err());
}
