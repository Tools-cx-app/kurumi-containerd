// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::io::{self, Cursor, Read, Write};

use super::*;

/// Models streams that complete each read or write in small pieces.
struct Fragmented<T>(T);

impl<T> Read for Fragmented<T>
where
    T: Read,
{
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let length = buffer.len().min(3);
        self.0.read(&mut buffer[..length])
    }
}

impl<T> Write for Fragmented<T>
where
    T: Write,
{
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.0.write(&buffer[..buffer.len().min(3)])
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[test]
fn frames_preserve_boundaries_across_partial_io() {
    let mut writer = Fragmented(Vec::new());
    write_frame(&mut writer, &Response::Status(23)).unwrap();
    write_frame(&mut writer, &Response::Error("failed: 容器".into())).unwrap();
    let payload = br#"{"result":"status","value":23}"#;
    assert_eq!(
        u32::from_be_bytes(writer.0[..4].try_into().unwrap()) as usize,
        payload.len()
    );
    assert_eq!(&writer.0[4..4 + payload.len()], payload);

    let mut reader = Fragmented(Cursor::new(writer.0));
    assert!(matches!(
        read_frame(&mut reader).unwrap(),
        Response::Status(23)
    ));
    assert!(
        matches!(read_frame(&mut reader).unwrap(), Response::Error(error) if error == "failed: 容器")
    );
    assert!(read_frame::<Response>(&mut reader).is_err());
}

#[test]
fn frame_limit_accepts_exact_boundary_and_rejects_larger_messages() {
    // A serialized JSON string adds two quote bytes.
    let value = "x".repeat(MAX_FRAME - 2);
    let mut bytes = Vec::new();
    write_frame(&mut bytes, &value).unwrap();
    assert_eq!(bytes.len(), MAX_FRAME + 4);
    assert_eq!(read_frame::<String>(bytes.as_slice()).unwrap(), value);

    let mut output = Vec::new();
    let error = write_frame(&mut output, &(value + "x")).unwrap_err();
    assert!(error.to_string().contains("size limit"));
    assert_eq!(
        output,
        Vec::<u8>::new(),
        "oversized writes must not emit a header"
    );

    for length in [u32::try_from(MAX_FRAME + 1).unwrap(), u32::MAX] {
        let mut bytes = length.to_be_bytes().to_vec();
        bytes.extend_from_slice(b"unread body");
        let mut reader = Cursor::new(bytes);
        let error = read_frame::<Response>(&mut reader).unwrap_err();
        assert!(error.to_string().contains("size limit"));
        assert_eq!(reader.position(), 4, "reject before reading the body");
    }
}

#[test]
fn client_diagnostics_fit_within_the_existing_frame_limit() {
    let request = Request {
        config: None,
        operation: Operation::Run {
            command: vec!["x".repeat(MAX_FRAME - 256)],
        },
    };
    let wire = WireRequestRef {
        request: Some(&request),
        attach_stdio: true,
        client_log: &"y".repeat(256),
    };
    let mut bytes = Vec::new();
    wire.write(&mut bytes).unwrap();
    let decoded: WireRequest = read_frame(bytes.as_slice()).unwrap();
    assert_eq!(decoded.client_log, "");
    assert!(decoded.attach_stdio);
    assert!(matches!(decoded.request.unwrap().operation,
        Operation::Run { command } if command[0].len() == MAX_FRAME - 256));
}

#[test]
fn truncated_headers_and_bodies_keep_io_errors() {
    let mut bytes = Vec::new();
    write_frame(&mut bytes, &Response::Done).unwrap();
    for end in 0..bytes.len() {
        let error = read_frame::<Response>(&bytes[..end]).unwrap_err();
        assert!(
            matches!(error, kurumi_containerd_error::RuntimeError::Io(ref source) if source.kind() == io::ErrorKind::UnexpectedEof),
            "accepted truncated frame at {end}: {error}"
        );
    }
    let error = write_frame([].as_mut_slice(), &Response::Done).unwrap_err();
    assert!(
        matches!(error, kurumi_containerd_error::RuntimeError::Io(source) if source.kind() == io::ErrorKind::WriteZero)
    );
}

#[test]
fn malformed_json_and_unknown_responses_are_rejected() {
    for payload in [
        "",
        "{",
        "null",
        r#"{"result":"unknown"}"#,
        r#"{"result":"status","value":"0"}"#,
    ] {
        let mut bytes = u32::try_from(payload.len()).unwrap().to_be_bytes().to_vec();
        bytes.extend_from_slice(payload.as_bytes());
        let error = read_frame::<Response>(bytes.as_slice()).unwrap_err();
        assert!(
            matches!(error, kurumi_containerd_error::RuntimeError::Json(_)),
            "{payload}: {error}"
        );
    }
}

#[test]
fn requests_preserve_operation_fields_and_stdio_policy() {
    for (operation, name, stdio) in [
        (
            Operation::Install {
                archive: "/tmp/root fs.tar".into(),
                size: Some(1 << 32),
                force: true,
            },
            "install",
            false,
        ),
        (
            Operation::Backup {
                output: "/tmp/backup.tar".into(),
            },
            "backup",
            false,
        ),
        (
            Operation::Export {
                output: "/tmp/export.kurumi".into(),
            },
            "export",
            false,
        ),
        (Operation::Start { foreground: false }, "start", true),
        (Operation::Start { foreground: true }, "start", true),
        (Operation::Restart { foreground: false }, "restart", true),
        (Operation::Restart { foreground: true }, "restart", true),
        (Operation::Stop, "stop", false),
        (
            Operation::Enter {
                user: "root".into(),
                shell: Some("/bin/sh -l".into()),
            },
            "enter",
            true,
        ),
        (
            Operation::Run {
                command: vec!["/bin/echo".into(), "hello world".into()],
            },
            "run",
            true,
        ),
        (Operation::Info, "info", false),
        (Operation::Pid, "pid", false),
        (Operation::List, "list", false),
        (Operation::Scan, "scan", false),
        (Operation::Check, "check", false),
    ] {
        assert_eq!(operation.name(), name);
        assert_eq!(operation.uses_stdio(), stdio, "{name}");
        let request = WireRequest {
            request: Some(Request {
                config: None,
                operation,
            }),
            client_log: String::new(),
            attach_stdio: stdio,
        };
        let expected = serde_json::to_value(&request).unwrap();
        assert_eq!(expected["request"]["operation"]["operation"], name);
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &request).unwrap();
        let decoded: WireRequest = read_frame(bytes.as_slice()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), expected);
    }
}

#[test]
fn service_requires_config_only_for_container_jobs() {
    let mut service = Service::default();
    let check = service
        .prepare(Request {
            config: None,
            operation: Operation::Check,
        })
        .unwrap()
        .unwrap();
    assert!(!check.cancellable());
    for operation in [Operation::List, Operation::Scan] {
        assert!(
            matches!(service.prepare(Request { config: None, operation }).unwrap(), Err(Response::Containers(states)) if states.is_empty())
        );
    }
    for operation in [
        Operation::Info,
        Operation::Start { foreground: false },
        Operation::Stop,
    ] {
        let error = service
            .prepare(Request {
                config: None,
                operation,
            })
            .err()
            .unwrap();
        assert!(
            error
                .to_string()
                .contains("container configuration is required")
        );
    }
}

#[test]
fn service_rejects_untrusted_container_names_before_opening_runtime_state() {
    let mut service = Service::default();
    for name in [
        "",
        ".",
        "..",
        "../escape",
        "/absolute",
        "has space",
        "line\nbreak",
        "nul\0byte",
        &"x".repeat(256),
    ] {
        let config = serde_json::from_value(serde_json::json!({
            "runtime": {}, "container": { "name": name, "rootfs": "/does-not-exist" }
        }))
        .unwrap();
        let error = service
            .prepare(Request {
                config: Some(config),
                operation: Operation::Info,
            })
            .err()
            .unwrap();
        assert!(
            error.to_string().contains("invalid container name"),
            "{name:?}: {error}"
        );
    }
    assert!(
        matches!(service.prepare(Request { config: None, operation: Operation::List }).unwrap(), Err(Response::Containers(states)) if states.is_empty())
    );
}
