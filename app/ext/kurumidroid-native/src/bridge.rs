// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-3.0-only

//! Root-verified process bridge and UDS/Binder session manager.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{Value, json};

#[cfg(target_os = "android")]
use crate::binder_probe;
#[cfg(target_os = "linux")]
use crate::uds_probe;

const MAX_EVENT_QUEUE: usize = 2048;
const MAX_STDERR_BYTES: usize = 8192;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
const RPC_TIMEOUT: Duration = Duration::from_secs(60);

#[cfg(target_os = "android")]
const EXPECTED_TRANSPORT: &str = "binder";
#[cfg(not(target_os = "android"))]
const EXPECTED_TRANSPORT: &str = "uds";

#[cfg(target_os = "android")]
const EXPECTED_ENDPOINT: &str = binder_probe::BINDER_SERVICE;
#[cfg(target_os = "linux")]
const EXPECTED_ENDPOINT: &str = uds_probe::SOCKET_PATH;
#[cfg(not(any(target_os = "android", target_os = "linux")))]
const EXPECTED_ENDPOINT: &str = "/var/kurumidroid/socket.sock";

#[cfg(target_os = "android")]
const DEFAULT_HOME: &str = "/data/adb/kurumidroid";
#[cfg(not(target_os = "android"))]
const DEFAULT_HOME: &str = "/root";

#[derive(Serialize)]
pub(crate) struct DirectProbe {
    pub transport: &'static str,
    pub endpoint: &'static str,
    pub daemon_pid: i32,
    pub peer_root_verified: bool,
}

pub(crate) fn effective_uid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: geteuid has no preconditions and always succeeds.
        unsafe { libc::geteuid() }
    }
    #[cfg(not(unix))]
    {
        u32::MAX
    }
}

pub(crate) fn real_uid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: getuid has no preconditions and always succeeds.
        unsafe { libc::getuid() }
    }
    #[cfg(not(unix))]
    {
        u32::MAX
    }
}

struct EventQueue {
    events: Mutex<VecDeque<Value>>,
    notify: Condvar,
}

impl EventQueue {
    fn new() -> Self {
        Self {
            events: Mutex::new(VecDeque::new()),
            notify: Condvar::new(),
        }
    }

    fn push(&self, event: Value) {
        let mut queue = self
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if queue.len() >= MAX_EVENT_QUEUE {
            queue.pop_front();
        }
        queue.push_back(event);
        drop(queue);
        self.notify.notify_all();
    }

    fn drain_wait(&self, wait: Duration) -> Vec<Value> {
        let mut queue = self
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if queue.is_empty() && !wait.is_zero() {
            let (guard, _) = self
                .notify
                .wait_timeout(queue, wait)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            queue = guard;
        }
        queue.drain(..).collect()
    }
}

type PendingMap = Arc<Mutex<HashMap<u64, mpsc::SyncSender<Result<Value, String>>>>>;

struct BridgeSession {
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
    pending: PendingMap,
    events: Arc<EventQueue>,
    stderr_log: Arc<Mutex<String>>,
    next_id: AtomicU64,
}

impl BridgeSession {
    fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        {
            let mut pending = self
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            pending.insert(id, tx);
        }

        let payload = json!({ "id": id, "method": method, "params": params });
        let write_result = {
            let mut stdin = self
                .stdin
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            serde_json::to_writer(&mut *stdin, &payload)
                .map_err(|e| format!("failed to serialize bridge request: {e}"))
                .and_then(|()| {
                    stdin
                        .write_all(b"\n")
                        .and_then(|()| stdin.flush())
                        .map_err(|e| format!("failed to write to root bridge: {e}"))
                })
        };

        if let Err(error) = write_result {
            let mut pending = self
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            pending.remove(&id);
            return Err(self.annotate_error(error));
        }

        match rx.recv_timeout(timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let mut pending = self
                    .pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                pending.remove(&id);
                Err(self.annotate_error(format!("bridge call '{method}' timed out")))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(self.annotate_error("root daemon bridge closed unexpectedly".to_owned()))
            }
        }
    }

    fn annotate_error(&self, base: String) -> String {
        let stderr = self
            .stderr_log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .trim()
            .to_owned();
        if stderr.is_empty() {
            base
        } else {
            format!("{base} ({stderr})")
        }
    }

    fn shutdown(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn global_session() -> &'static Mutex<Option<Arc<BridgeSession>>> {
    static SESSION: OnceLock<Mutex<Option<Arc<BridgeSession>>>> = OnceLock::new();
    SESSION.get_or_init(|| Mutex::new(None))
}

pub(crate) fn platform_info_json() -> String {
    let euid = effective_uid();
    let uid = real_uid();
    json!({
        "os": std::env::consts::OS,
        "transport": EXPECTED_TRANSPORT,
        "endpoint": EXPECTED_ENDPOINT,
        "uid": uid,
        "euid": euid,
        "is_root": euid == 0,
        "default_binary": default_binary_hint(),
        "default_home": default_home_hint(),
    })
    .to_string()
}

fn default_binary_hint() -> String {
    discover_binary(None).unwrap_or_else(|| {
        if cfg!(target_os = "android") {
            "/system/bin/kurumidroid".to_owned()
        } else {
            "/usr/local/bin/kurumidroid".to_owned()
        }
    })
}

fn default_home_hint() -> String {
    if let Ok(val) = std::env::var("KURUMIDROID_HOME")
        && Path::new(&val).is_absolute()
    {
        return val;
    }
    if effective_uid() == 0
        && let Ok(val) = std::env::var("HOME")
        && Path::new(&val).is_absolute()
    {
        return val;
    }
    DEFAULT_HOME.to_owned()
}

fn discover_binary(override_path: Option<&str>) -> Option<String> {
    if let Some(path) = override_path.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(path.to_owned());
    }
    let candidates: &[&str] = if cfg!(target_os = "android") {
        &[
            "/system/bin/kurumidroid",
            "/data/adb/modules/kurumidroid/bin/kurumidroid",
            "/sbin/kurumidroid",
            "/data/local/tmp/kurumidroid",
        ]
    } else {
        &[
            "/usr/local/bin/kurumidroid",
            "/usr/bin/kurumidroid",
            "/bin/kurumidroid",
        ]
    };
    for candidate in candidates {
        if Path::new(candidate).is_file() {
            return Some((*candidate).to_owned());
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let full = dir.join("kurumidroid");
            if full.is_file() {
                return Some(full.to_string_lossy().into_owned());
            }
        }
    }
    None
}

#[cfg(target_os = "android")]
fn discover_su() -> String {
    for candidate in [
        "/system/bin/su",
        "/system/xbin/su",
        "/sbin/su",
        "/debug_ramdisk/su",
    ] {
        if Path::new(candidate).is_file() {
            return candidate.to_owned();
        }
    }
    "su".to_owned()
}

#[cfg(any(target_os = "android", test))]
fn shell_escape_single(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('\'');
    for ch in value.chars() {
        if ch == '\'' {
            escaped.push_str("'\\''");
        } else {
            escaped.push(ch);
        }
    }
    escaped.push('\'');
    escaped
}

#[cfg(target_os = "linux")]
fn linux_sudo_noninteractive_available() -> bool {
    Command::new("sudo")
        .args(["-n", "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn spawn_bridge_process(
    binary: &str,
    home: &str,
) -> Result<(Child, &'static str, Option<DirectProbe>), String> {
    let euid = effective_uid();

    if euid == 0 {
        let direct_probe = run_direct_probe()?;
        let child = Command::new(binary)
            .arg("__app-bridge")
            .env("HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to launch root bridge '{binary}': {e}"))?;
        return Ok((child, "direct-root", direct_probe));
    }

    #[cfg(target_os = "android")]
    {
        let su = discover_su();
        let command_line = format!(
            "HOME={} exec {} __app-bridge",
            shell_escape_single(home),
            shell_escape_single(binary)
        );
        let child = Command::new(&su)
            .args(["-c", &command_line])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                format!(
                    "failed to request Android root via '{su}': {e}. Ensure Magisk, KernelSU, or APatch root access is granted."
                )
            })?;
        return Ok((child, "su", None));
    }

    #[cfg(target_os = "linux")]
    {
        if linux_sudo_noninteractive_available() {
            let child = Command::new("sudo")
                .args(["-n", "env", &format!("HOME={home}"), binary, "__app-bridge"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("failed to launch root bridge via sudo: {e}"))?;
            return Ok((child, "sudo", None));
        }
        let child = Command::new("pkexec")
            .args(["env", &format!("HOME={home}"), binary, "__app-bridge"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                format!(
                    "failed to request root permission via pkexec: {e}. Run Kurumidroid as root or install polkit (pkexec)."
                )
            })?;
        Ok((child, "pkexec", None))
    }

    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    {
        let _ = (binary, home);
        Err(
            "Kurumidroid daemon UDS/Binder transport is only supported on Linux and Android"
                .to_owned(),
        )
    }
}

fn run_direct_probe() -> Result<Option<DirectProbe>, String> {
    #[cfg(target_os = "linux")]
    {
        uds_probe::probe_daemon()
    }
    #[cfg(target_os = "android")]
    {
        binder_probe::probe_daemon()
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        Ok(None)
    }
}

pub(crate) fn connect(
    binary_path: Option<String>,
    home_path: Option<String>,
) -> Result<String, String> {
    disconnect()?;

    let binary = discover_binary(binary_path.as_deref()).ok_or_else(|| {
        "kurumidroid binary not found; specify its path (for example /system/bin/kurumidroid or /usr/local/bin/kurumidroid)".to_owned()
    })?;
    let home = home_path
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(default_home_hint);
    if !Path::new(&home).is_absolute() {
        return Err(format!("HOME path must be absolute: {home}"));
    }

    let (mut child, elevation, direct_probe) = spawn_bridge_process(&binary, &home)?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "bridge stdin pipe unavailable".to_owned())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "bridge stdout pipe unavailable".to_owned())?;
    let stderr = child.stderr.take();

    let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
    let events = Arc::new(EventQueue::new());
    let stderr_log = Arc::new(Mutex::new(String::new()));

    if let Some(mut err_pipe) = stderr {
        let log_buf = Arc::clone(&stderr_log);
        thread::spawn(move || {
            let mut chunk = [0_u8; 1024];
            while let Ok(n) = err_pipe.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let text = String::from_utf8_lossy(&chunk[..n]);
                let mut guard = log_buf
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if guard.len() < MAX_STDERR_BYTES {
                    let remaining = MAX_STDERR_BYTES - guard.len();
                    let slice = &text[..text.floor_char_boundary(remaining)];
                    guard.push_str(slice);
                }
            }
        });
    }

    {
        let pending_reader = Arc::clone(&pending);
        let events_reader = Arc::clone(&events);
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            while let Ok(n) = reader.read_line(&mut line) {
                if n == 0 {
                    break;
                }
                let trimmed = line.trim();
                if !trimmed.is_empty()
                    && let Ok(msg) = serde_json::from_str::<Value>(trimmed)
                {
                    if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                        let sender = {
                            let mut map = pending_reader
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            map.remove(&id)
                        };
                        if let Some(tx) = sender {
                            let outcome = if msg.get("ok").and_then(Value::as_bool) == Some(true) {
                                Ok(msg.get("result").cloned().unwrap_or(Value::Null))
                            } else {
                                let code = msg
                                    .pointer("/error/code")
                                    .and_then(Value::as_str)
                                    .unwrap_or("BRIDGE_ERROR");
                                let detail = msg
                                    .pointer("/error/message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("daemon bridge error");
                                Err(format!("{code}: {detail}"))
                            };
                            let _ = tx.send(outcome);
                        }
                    } else if msg.get("event").and_then(Value::as_str).is_some() {
                        events_reader.push(msg);
                    }
                }
                line.clear();
            }
            let mut map = pending_reader
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (_, tx) in map.drain() {
                let _ = tx.send(Err("root bridge process exited".to_owned()));
            }
        });
    }

    let session = Arc::new(BridgeSession {
        child: Mutex::new(child),
        stdin: Mutex::new(stdin),
        pending,
        events,
        stderr_log,
        next_id: AtomicU64::new(1),
    });

    let handshake = match session.call("handshake", json!({}), HANDSHAKE_TIMEOUT) {
        Ok(value) => value,
        Err(error) => {
            session.shutdown();
            return Err(format!("root permission verification failed: {error}"));
        }
    };

    let root_ok = handshake.get("root_verified").and_then(Value::as_bool) == Some(true)
        && handshake.get("euid").and_then(Value::as_u64) == Some(0);
    let transport_ok =
        handshake.get("transport").and_then(Value::as_str) == Some(EXPECTED_TRANSPORT);
    if !root_ok || !transport_ok {
        session.shutdown();
        return Err(format!(
            "refused unverified daemon bridge (expected euid=0 and transport={EXPECTED_TRANSPORT})"
        ));
    }

    {
        let mut slot = global_session()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *slot = Some(session);
    }

    let mut summary = handshake;
    if let Some(obj) = summary.as_object_mut() {
        obj.insert("elevation".to_owned(), json!(elevation));
        obj.insert("binary".to_owned(), json!(binary));
        obj.insert("direct_probe".to_owned(), json!(direct_probe));
    }
    Ok(summary.to_string())
}

pub(crate) fn disconnect() -> Result<bool, String> {
    let previous = {
        let mut slot = global_session()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.take()
    };
    if let Some(session) = previous {
        session.shutdown();
    }
    Ok(true)
}

pub(crate) fn call(method: &str, params_json: &str) -> Result<String, String> {
    let session = {
        let slot = global_session()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.clone()
    }
    .ok_or_else(|| "not connected to root daemon bridge".to_owned())?;

    let params: Value = if params_json.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(params_json)
            .map_err(|e| format!("invalid JSON parameters for '{method}': {e}"))?
    };

    let result = session.call(method, params, RPC_TIMEOUT)?;
    Ok(result.to_string())
}

pub(crate) fn poll_terminal_events(wait_ms: Option<u32>) -> Result<String, String> {
    let session = {
        let slot = global_session()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.clone()
    };
    let Some(session) = session else {
        return Ok("[]".to_owned());
    };
    let wait = Duration::from_millis(u64::from(wait_ms.unwrap_or(0).min(1000)));
    let drained = session.events.drain_wait(wait);
    serde_json::to_string(&drained).map_err(|e| e.to_string())
}

pub(crate) fn stage_temp_file(file_name: &str, data_b64: &str) -> Result<String, String> {
    let sanitized: String = Path::new(file_name)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("archive.bin")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let bytes = base64_decode(data_b64)?;
    let dir = std::env::temp_dir().join("kurumidroid-app");
    fs::create_dir_all(&dir).map_err(|e| format!("failed to create staging dir: {e}"))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let dest: PathBuf = dir.join(format!("{stamp}-{sanitized}"));
    fs::write(&dest, bytes).map_err(|e| format!("failed to write staged file: {e}"))?;
    Ok(dest.to_string_lossy().into_owned())
}

pub(crate) fn read_file_base64(path: &str) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("failed to read '{path}': {e}"))?;
    Ok(base64_encode(&bytes))
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = usize::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, usize::from);
        let b2 = chunk.get(2).copied().map_or(0, usize::from);
        let combined = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(TABLE[(combined >> 18) & 0x3f]));
        out.push(char::from(TABLE[(combined >> 12) & 0x3f]));
        if chunk.len() > 1 {
            out.push(char::from(TABLE[(combined >> 6) & 0x3f]));
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(TABLE[combined & 0x3f]));
        } else {
            out.push('=');
        }
    }
    out
}

fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(4) {
        return Err("invalid base64 payload length".to_owned());
    }
    let val = |byte: u8| -> Result<u8, String> {
        match byte {
            b'A'..=b'Z' => Ok(byte - b'A'),
            b'a'..=b'z' => Ok(byte - b'a' + 26),
            b'0'..=b'9' => Ok(byte - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(format!("invalid base64 byte: {byte}")),
        }
    };
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.as_chunks::<4>().0 {
        let a = u32::from(val(chunk[0])?);
        let b = u32::from(val(chunk[1])?);
        let c = if chunk[2] == b'=' {
            0
        } else {
            u32::from(val(chunk[2])?)
        };
        let d = if chunk[3] == b'=' {
            0
        } else {
            u32::from(val(chunk[3])?)
        };
        let combined = (a << 18) | (b << 12) | (c << 6) | d;
        let [_, b0, b1, b2] = combined.to_be_bytes();
        out.push(b0);
        if chunk[2] != b'=' {
            out.push(b1);
        }
        if chunk[3] != b'=' {
            out.push(b2);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_escape_wraps_and_escapes_quotes() {
        assert_eq!(shell_escape_single("/data/adb/bin"), "'/data/adb/bin'");
        assert_eq!(shell_escape_single("a'b"), "'a'\\''b'");
    }

    #[test]
    fn base64_round_trip() {
        let raw = b"kurumidroid UDS/Binder root bridge";
        let encoded = base64_encode(raw);
        let decoded = base64_decode(&encoded).expect("valid base64");
        assert_eq!(decoded, raw);
    }

    #[test]
    fn platform_info_reports_transport() {
        let info: Value = serde_json::from_str(&platform_info_json()).expect("valid json");
        let transport = info.get("transport").and_then(Value::as_str);
        assert!(matches!(transport, Some("uds" | "binder")));
    }
}
