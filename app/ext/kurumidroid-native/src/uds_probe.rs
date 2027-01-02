// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-3.0-only

//! Direct Linux UDS peer-credential probe for the Kurumidroid daemon.

use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use serde_json::{Value, json};
use uds::UnixStreamExt as _;

use crate::bridge::{DirectProbe, effective_uid};

pub(crate) const SOCKET_PATH: &str = "/var/kurumidroid/socket.sock";
pub(crate) const LEGACY_SOCKET_PATH: &str = "/var/kurumi/socket.sock";
const MAX_FRAME: usize = 4 * 1024 * 1024;

/// Verifies local root privilege and probes `/var/kurumidroid/socket.sock` (or
/// legacy `/var/kurumi/socket.sock`) using `SO_PEERCRED` (`euid == 0`).
/// Returns `Ok(None)` if no daemon is listening yet.
pub(crate) fn probe_daemon() -> Result<Option<DirectProbe>, String> {
    let euid = effective_uid();
    if euid != 0 {
        return Err(format!(
            "direct UDS connection requires root privileges (euid={euid})"
        ));
    }

    if let Some(probe) = probe_socket(SOCKET_PATH)? {
        return Ok(Some(probe));
    }
    probe_socket(LEGACY_SOCKET_PATH)
}

fn probe_socket(path: &'static str) -> Result<Option<DirectProbe>, String> {
    let mut stream = match UnixStream::connect(path) {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(error) => {
            return Err(format!("failed to connect to {path}: {error}"));
        }
    };

    let peer = stream
        .initial_peer_credentials()
        .map_err(|e| format!("failed to read UDS SO_PEERCRED: {e}"))?;
    if peer.euid() != 0 {
        return Err(format!(
            "refusing non-root daemon UDS peer (euid={})",
            peer.euid()
        ));
    }
    let daemon_pid = peer
        .pid()
        .map(|pid| i32::try_from(pid.get()).unwrap_or(0))
        .filter(|pid| *pid > 0)
        .ok_or_else(|| "daemon UDS peer PID is unavailable".to_owned())?;

    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let wire = json!({
        "request": {
            "config": null,
            "operation": { "operation": "list" },
        },
        "attach_stdio": false,
    });
    let payload = serde_json::to_vec(&wire).map_err(|e| e.to_string())?;
    let len = u32::try_from(payload.len()).map_err(|e| e.to_string())?;
    stream
        .write_all(&len.to_be_bytes())
        .and_then(|()| stream.write_all(&payload))
        .map_err(|e| format!("failed to send UDS probe frame: {e}"))?;

    let mut header = [0_u8; 4];
    stream
        .read_exact(&mut header)
        .map_err(|e| format!("failed to read UDS probe reply header: {e}"))?;
    let reply_len = u32::from_be_bytes(header) as usize;
    if reply_len > MAX_FRAME {
        return Err("daemon UDS reply exceeds frame limit".to_owned());
    }
    let mut reply_bytes = vec![0_u8; reply_len];
    stream
        .read_exact(&mut reply_bytes)
        .map_err(|e| format!("failed to read UDS probe reply body: {e}"))?;
    let reply: Value = serde_json::from_slice(&reply_bytes)
        .map_err(|e| format!("invalid daemon UDS JSON reply: {e}"))?;
    if reply.get("result").and_then(Value::as_str) == Some("error") {
        let message = reply
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or("daemon probe error");
        return Err(message.to_owned());
    }

    Ok(Some(DirectProbe {
        transport: "uds",
        endpoint: path,
        daemon_pid,
        peer_root_verified: true,
    }))
}
