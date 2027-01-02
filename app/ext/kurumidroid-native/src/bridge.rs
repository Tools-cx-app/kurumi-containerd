// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-3.0-only

//! Root-verified UDS/Binder daemon session manager.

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
const ROOT_PROMPT_TIMEOUT: Duration = Duration::from_secs(60);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
const RPC_TIMEOUT: Duration = Duration::from_secs(60);
const DAEMON_OFFLINE_MARKER: &str = "KURUMIDROID_ERR_DAEMON_OFFLINE";
const APP_PACKAGE_ID: &str = "com.hutao.kurumidroid";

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
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(error),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let mut pending = self
                    .pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                pending.remove(&id);
                Err(self.annotate_error(format!("TIMEOUT: bridge call '{method}' timed out")))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(self.annotate_error(
                "BRIDGE_EXITED: root daemon bridge closed unexpectedly".to_owned(),
            )),
        }
    }

    fn stderr_snapshot(&self) -> String {
        self.stderr_log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .trim()
            .to_owned()
    }

    fn annotate_error(&self, base: String) -> String {
        let stderr = self.stderr_snapshot();
        if stderr.is_empty() || base.contains(&stderr) {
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
    let data_dir = resolve_app_data_dir();
    let bundled_binary = resolve_bundled_binary();
    json!({
        "os": std::env::consts::OS,
        "transport": EXPECTED_TRANSPORT,
        "endpoint": EXPECTED_ENDPOINT,
        "uid": uid,
        "euid": euid,
        "is_root": euid == 0,
        "data_dir": data_dir.to_string_lossy(),
        "bundled_binary": bundled_binary.map(|path| path.to_string_lossy().into_owned()),
    })
    .to_string()
}

fn shell_single_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for ch in value.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn resolve_app_data_dir() -> PathBuf {
    if let Some(dir) = nsh_core::data_dir() {
        if dir.is_absolute() {
            return dir;
        }
        if let Ok(cwd) = std::env::current_dir() {
            return cwd.join(dir);
        }
    }

    #[cfg(target_os = "android")]
    {
        let user_id = real_uid() / 100_000;
        let user_dir = PathBuf::from(format!("/data/user/{user_id}/{APP_PACKAGE_ID}/files"));
        if user_dir.parent().is_some_and(Path::exists) {
            return user_dir;
        }
        PathBuf::from(format!("/data/data/{APP_PACKAGE_ID}/files"))
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            let path = PathBuf::from(xdg);
            if path.is_absolute() {
                return path.join(APP_PACKAGE_ID);
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            let path = PathBuf::from(home);
            if path.is_absolute() {
                return path.join(".local/share").join(APP_PACKAGE_ID);
            }
        }
        PathBuf::from("/var/lib/kurumidroid")
    }

    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    {
        std::env::temp_dir().join(APP_PACKAGE_ID)
    }
}

#[cfg(any(target_os = "android", test))]
fn parse_native_lib_dir_from_maps(maps: &str) -> Option<PathBuf> {
    for line in maps.lines() {
        let Some(path_str) = line.split_whitespace().last() else {
            continue;
        };
        if !path_str.starts_with('/') || !path_str.ends_with(".so") {
            continue;
        }
        if !path_str.contains(APP_PACKAGE_ID) || !path_str.contains("/lib/") {
            continue;
        }
        if let Some(dir) = Path::new(path_str).parent() {
            return Some(dir.to_path_buf());
        }
    }
    None
}

fn resolve_bundled_binary() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        if let Ok(maps) = fs::read_to_string("/proc/self/maps")
            && let Some(lib_dir) = parse_native_lib_dir_from_maps(&maps)
        {
            let bundled = lib_dir.join("libkurumidroid.so");
            if bundled.is_file() {
                return Some(bundled);
            }
        }
        None
    }

    #[cfg(target_os = "linux")]
    {
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        for relative in ["nsh/assets/bin/kurumidroid", "kurumidroid"] {
            let candidate = dir.join(relative);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    {
        None
    }
}

fn build_bridge_shell_script(
    bundled_binary: Option<&Path>,
    app_data_dir: &Path,
    android: bool,
) -> String {
    let mut script = String::from("BIN=''; ");

    // Prefer the bundled kurumidroid binary (Android jniLibs libkurumidroid.so or Linux asset).
    if let Some(bundled) = bundled_binary {
        let quoted = shell_single_quote(&bundled.to_string_lossy());
        script.push_str(&format!("if [ -x {quoted} ]; then BIN={quoted}; fi; "));
    }

    if android {
        script.push_str(&format!(
            "if [ -z \"$BIN\" ]; then \
               for p in /data/app/*/{APP_PACKAGE_ID}-*/lib/*/libkurumidroid.so \
                        /data/app/{APP_PACKAGE_ID}-*/lib/*/libkurumidroid.so; do \
                 if [ -x \"$p\" ]; then BIN=\"$p\"; break; fi; \
               done; \
             fi; "
        ));
    }

    // Fall back to a running daemon executable discovered via /proc.
    script.push_str(
        "if [ -z \"$BIN\" ]; then \
           for d in /proc/[0-9]*; do \
             [ -r \"$d/cmdline\" ] || continue; \
             cmd=$(tr '\\0' ' ' < \"$d/cmdline\" 2>/dev/null); \
             case \" $cmd \" in \
               *'kurumidroid'*' __daemon '*|*'kurumidroid'*' __handoff '*) \
                 exe=$(readlink \"$d/exe\" 2>/dev/null || true); \
                 exe=${exe% (deleted)}; \
                 if [ -n \"$exe\" ] && [ -x \"$exe\" ]; then BIN=\"$exe\"; break; fi ;; \
             esac; \
           done; \
         fi; ",
    );

    let candidates: &[&str] = if android {
        &[
            "/data/adb/modules/kurumidroid/bin/kurumidroid",
            "/data/adb/modules/kurumidroid/bin/kurumidroid.bin",
            "/system/bin/kurumidroid",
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

    script.push_str("if [ -z \"$BIN\" ]; then for p in");
    for candidate in candidates {
        script.push(' ');
        script.push_str(&shell_single_quote(candidate));
    }
    script.push_str(
        "; do if [ -x \"$p\" ]; then BIN=\"$p\"; break; fi; done; fi; \
         if [ -z \"$BIN\" ]; then BIN=$(command -v kurumidroid 2>/dev/null || true); fi; \
         if [ -z \"$BIN\" ]; then echo '",
    );
    script.push_str(DAEMON_OFFLINE_MARKER);
    script.push_str(": kurumidroid binary not found' >&2; exit 2; fi; ");

    let quoted_home = shell_single_quote(&app_data_dir.to_string_lossy());
    script.push_str(&format!(
        "DHOME={quoted_home}; \
         mkdir -p \"$DHOME\" 2>/dev/null || true; \
         export KURUMIDROID_HOME=\"$DHOME\"; export HOME=\"$DHOME\"; \
         exec \"$BIN\" __app-bridge"
    ));
    script
}

#[cfg(target_os = "android")]
struct VerifiedSu {
    program: String,
    mount_master: bool,
}

#[cfg(target_os = "android")]
fn run_probe_command(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<(Option<i32>, String, String), std::io::Error> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_handle = thread::spawn(move || {
        let mut buf = String::new();
        if let Some(ref mut pipe) = stdout_pipe {
            let _ = pipe.read_to_string(&mut buf);
        }
        buf
    });
    let stderr_handle = thread::spawn(move || {
        let mut buf = String::new();
        if let Some(ref mut pipe) = stderr_pipe {
            let _ = pipe.read_to_string(&mut buf);
        }
        buf
    });

    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(40));
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok((status.and_then(|s| s.code()), stdout, stderr))
}

#[cfg(target_os = "android")]
fn verify_android_su() -> Result<VerifiedSu, String> {
    let candidates = [
        "/system/bin/su",
        "/system/xbin/su",
        "/sbin/su",
        "/debug_ramdisk/su",
        "/data/adb/ksu/bin/su",
        "/data/adb/ap/bin/su",
        "su",
    ];
    let mut last_error: Option<String> = None;

    for candidate in candidates {
        match run_probe_command(candidate, &["-M", "-c", "id -u"], ROOT_PROMPT_TIMEOUT) {
            Ok((Some(0), stdout, _)) if stdout.trim() == "0" => {
                return Ok(VerifiedSu {
                    program: candidate.to_owned(),
                    mount_master: true,
                });
            }
            Ok((code, stdout, stderr)) => {
                match run_probe_command(candidate, &["-c", "id -u"], ROOT_PROMPT_TIMEOUT) {
                    Ok((Some(0), plain_out, _)) if plain_out.trim() == "0" => {
                        return Ok(VerifiedSu {
                            program: candidate.to_owned(),
                            mount_master: false,
                        });
                    }
                    Ok((plain_code, plain_out, plain_err)) => {
                        let detail = [
                            plain_err.trim(),
                            stderr.trim(),
                            plain_out.trim(),
                            stdout.trim(),
                        ]
                        .into_iter()
                        .find(|s| !s.is_empty())
                        .unwrap_or("root request denied or returned non-zero uid");
                        return Err(format!(
                            "ROOT_DENIED: su '{candidate}' failed (exit={code:?}/{plain_code:?}): {detail}"
                        ));
                    }
                    Err(err) => {
                        last_error = Some(format!("su '{candidate}' failed: {err}"));
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => {
                last_error = Some(format!("failed to invoke '{candidate}': {err}"));
            }
        }
    }

    Err(format!(
        "ROOT_DENIED: {}",
        last_error.unwrap_or_else(|| {
            "no su binary available; install Magisk, KernelSU, or APatch and grant root access"
                .to_owned()
        })
    ))
}

#[cfg(target_os = "linux")]
fn linux_sudo_noninteractive_available() -> bool {
    Command::new("sudo")
        .args(["-n", "id", "-u"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|out| out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "0")
}

fn spawn_bridge_process() -> Result<(Child, &'static str, Option<DirectProbe>), String> {
    let euid = effective_uid();
    let app_data_dir = resolve_app_data_dir();
    let _ = fs::create_dir_all(&app_data_dir);
    let bundled_binary = resolve_bundled_binary();

    if euid == 0 {
        let direct_probe = run_direct_probe().ok().flatten();
        let running_exe = direct_probe
            .as_ref()
            .and_then(|probe| fs::read_link(format!("/proc/{}/exe", probe.daemon_pid)).ok())
            .map(|path| {
                let text = path.to_string_lossy();
                PathBuf::from(text.strip_suffix(" (deleted)").unwrap_or(&text))
            })
            .filter(|path| path.is_file());

        if let Some(binary) = bundled_binary.as_deref().or(running_exe.as_deref()) {
            let child = Command::new(binary)
                .arg("__app-bridge")
                .env("HOME", &app_data_dir)
                .env("KURUMIDROID_HOME", &app_data_dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("BRIDGE_EXITED: failed to launch root bridge: {e}"))?;
            return Ok((child, "direct-root", direct_probe));
        }

        let script = build_bridge_shell_script(
            bundled_binary.as_deref(),
            &app_data_dir,
            cfg!(target_os = "android"),
        );
        let shell = if cfg!(target_os = "android") {
            "/system/bin/sh"
        } else {
            "/bin/sh"
        };
        let child = Command::new(shell)
            .args(["-c", &script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("BRIDGE_EXITED: failed to launch root bridge shell: {e}"))?;
        return Ok((child, "direct-root", direct_probe));
    }

    #[cfg(target_os = "android")]
    {
        let su = verify_android_su()?;
        let script = build_bridge_shell_script(bundled_binary.as_deref(), &app_data_dir, true);
        let mut command = Command::new(&su.program);
        if su.mount_master {
            command.arg("-M");
        }
        let child = command
            .args(["-c", &script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                format!(
                    "ROOT_DENIED: failed to start root bridge via '{}': {e}",
                    su.program
                )
            })?;
        return Ok((child, if su.mount_master { "su -M" } else { "su" }, None));
    }

    #[cfg(target_os = "linux")]
    {
        let script = build_bridge_shell_script(bundled_binary.as_deref(), &app_data_dir, false);
        if linux_sudo_noninteractive_available() {
            let child = Command::new("sudo")
                .args(["-n", "/bin/sh", "-c", &script])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("ROOT_DENIED: failed to launch root bridge via sudo: {e}"))?;
            return Ok((child, "sudo", None));
        }
        let child = Command::new("pkexec")
            .args(["/bin/sh", "-c", &script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                format!(
                    "ROOT_DENIED: failed to request root permission via pkexec: {e}. Run Kurumidroid as root or install polkit (pkexec)."
                )
            })?;
        Ok((child, "pkexec", None))
    }

    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    {
        Err(
            "BRIDGE_EXITED: Kurumidroid daemon UDS/Binder transport is only supported on Linux and Android"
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

fn classify_startup_failure(stderr: &str, fallback: &str) -> String {
    let trimmed = stderr.trim();
    if trimmed.contains(DAEMON_OFFLINE_MARKER) {
        return format!(
            "DAEMON_OFFLINE: failed to reach or auto-start kurumidroid daemon on {EXPECTED_TRANSPORT} ({EXPECTED_ENDPOINT})"
        );
    }
    if trimmed.contains("__app-bridge")
        && (trimmed.contains("unrecognized subcommand") || trimmed.contains("unexpected argument"))
    {
        return format!(
            "BRIDGE_UNSUPPORTED: installed kurumidroid daemon/binary does not support __app-bridge ({trimmed}). Update kurumidroid and restart the daemon."
        );
    }
    let lower = trimmed.to_lowercase();
    if lower.contains("requires root")
        || lower.contains("not authorized")
        || lower.contains("dismissed")
        || lower.contains("authentication")
        || lower.contains("permission denied")
    {
        return format!("ROOT_DENIED: {trimmed}");
    }
    if trimmed.is_empty() {
        format!("DAEMON_OFFLINE: {fallback}")
    } else {
        format!("BRIDGE_EXITED: {trimmed}")
    }
}

pub(crate) fn connect() -> Result<String, String> {
    disconnect()?;

    let (mut child, elevation, direct_probe) = spawn_bridge_process()?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "BRIDGE_EXITED: bridge stdin pipe unavailable".to_owned())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "BRIDGE_EXITED: bridge stdout pipe unavailable".to_owned())?;
    let stderr = child.stderr.take();

    let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
    let events = Arc::new(EventQueue::new());
    let stderr_log = Arc::new(Mutex::new(String::new()));
    let (stderr_done_tx, stderr_done_rx) = mpsc::sync_channel::<()>(1);
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<Value, String>>(1);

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
            let _ = stderr_done_tx.send(());
        });
    } else {
        let _ = stderr_done_tx.send(());
    }

    {
        let pending_reader = Arc::clone(&pending);
        let events_reader = Arc::clone(&events);
        let stderr_reader = Arc::clone(&stderr_log);
        thread::spawn(move || {
            let mut ready_slot = Some(ready_tx);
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
                    } else if let Some(event) = msg.get("event").and_then(Value::as_str) {
                        match event {
                            "bridge.ready" => {
                                if let Some(tx) = ready_slot.take() {
                                    let data = msg.get("data").cloned().unwrap_or(Value::Null);
                                    let _ = tx.send(Ok(data));
                                }
                            }
                            _ => events_reader.push(msg),
                        }
                    }
                }
                line.clear();
            }

            let _ = stderr_done_rx.recv_timeout(Duration::from_millis(500));
            let captured_stderr = stderr_reader
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .trim()
                .to_owned();
            let exit_error = classify_startup_failure(
                &captured_stderr,
                "daemon is not reachable over UDS/Binder",
            );

            if let Some(tx) = ready_slot.take() {
                let _ = tx.send(Err(exit_error.clone()));
            }
            let mut map = pending_reader
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (_, tx) in map.drain() {
                let _ = tx.send(Err(exit_error.clone()));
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

    match ready_rx.recv_timeout(ROOT_PROMPT_TIMEOUT) {
        Ok(Ok(ready_data)) => {
            if ready_data.get("euid").and_then(Value::as_u64) != Some(0) {
                session.shutdown();
                return Err(
                    "ROOT_DENIED: bridge started without root privileges (euid != 0)".to_owned(),
                );
            }
        }
        Ok(Err(error)) => {
            session.shutdown();
            return Err(error);
        }
        Err(_) => {
            let stderr = session.stderr_snapshot();
            session.shutdown();
            return Err(classify_startup_failure(
                &stderr,
                "timed out connecting to daemon over UDS/Binder",
            ));
        }
    }

    let handshake = match session.call("handshake", json!({}), HANDSHAKE_TIMEOUT) {
        Ok(value) => value,
        Err(error) => {
            session.shutdown();
            return Err(error);
        }
    };

    let root_ok = handshake.get("root_verified").and_then(Value::as_bool) == Some(true)
        && handshake.get("euid").and_then(Value::as_u64) == Some(0);
    let transport_ok =
        handshake.get("transport").and_then(Value::as_str) == Some(EXPECTED_TRANSPORT);
    if !root_ok || !transport_ok {
        session.shutdown();
        return Err(format!(
            "ROOT_DENIED: refused unverified daemon bridge (expected euid=0 and transport={EXPECTED_TRANSPORT})"
        ));
    }
    if handshake.get("daemon_available").and_then(Value::as_bool) != Some(true) {
        session.shutdown();
        return Err(format!(
            "DAEMON_OFFLINE: daemon is not running on {EXPECTED_TRANSPORT} ({EXPECTED_ENDPOINT}); start kurumidroid daemon first"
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
    .ok_or_else(|| "NOT_CONNECTED: not connected to root daemon bridge".to_owned())?;

    let params: Value = if params_json.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(params_json)
            .map_err(|e| format!("BAD_REQUEST: invalid JSON parameters for '{method}': {e}"))?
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
    let dir = nsh_core::cache_dir()
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| resolve_app_data_dir().join("tmp"))
        .join("kurumidroid-staging");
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

    #[test]
    fn bridge_script_prefers_bundled_binary_and_uses_app_data_home() {
        let bundled =
            Path::new("/data/app/~~abc/com.hutao.kurumidroid-xyz/lib/arm64/libkurumidroid.so");
        let data_dir =
            Path::new("/data/user/0/com.hutao.kurumidroid/files/nsh/com.hutao.kurumidroid");
        let script = build_bridge_shell_script(Some(bundled), data_dir, true);
        assert!(script.contains("libkurumidroid.so"));
        assert!(
            script.contains("/data/user/0/com.hutao.kurumidroid/files/nsh/com.hutao.kurumidroid")
        );
        assert!(script.contains("mkdir -p \"$DHOME\""));
        assert!(script.contains("exec \"$BIN\" __app-bridge"));
    }

    #[test]
    fn maps_parser_extracts_android_native_lib_dir() {
        let sample = "7a1000-7a2000 r-xp 00000000 fd:00 123 /data/app/~~abc==/com.hutao.kurumidroid-def==/lib/arm64/libnsh.so\n";
        let dir = parse_native_lib_dir_from_maps(sample).expect("native lib dir");
        assert_eq!(
            dir,
            PathBuf::from("/data/app/~~abc==/com.hutao.kurumidroid-def==/lib/arm64")
        );
    }

    #[test]
    fn startup_failure_classifies_offline_daemon() {
        let err = classify_startup_failure(
            "KURUMIDROID_ERR_DAEMON_OFFLINE: daemon not running",
            "exited",
        );
        assert!(err.starts_with("DAEMON_OFFLINE:"));
    }

    #[test]
    fn startup_failure_distinguishes_missing_bridge_subcommand() {
        let err = classify_startup_failure(
            "error: unrecognized subcommand '__app-bridge'",
            "root bridge process exited",
        );
        assert!(err.starts_with("BRIDGE_UNSUPPORTED:"));
    }
}
