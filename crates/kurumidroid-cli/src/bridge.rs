// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

//! Root-verified JSON-RPC bridge for the native Kurumidroid app.
//!
//! Runs exclusively as root (`euid == 0`) and connects to the daemon over the
//! platform-native transport: Unix domain socket (`SO_PEERCRED` root check) on
//! Linux, or Android Binder (`Caller::Kernel { uid: 0 }`) on Android.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{self, BufRead as _, Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::os::fd::AsFd as _;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kurumidroid_abi::process::{effective_uid, is_interrupted, is_io_error, is_would_block};
use kurumidroid_abi::terminal::{PollEvents, WindowSize, poll, set_nonblocking, set_terminal_size};
use kurumidroid_config::{Config, ConfigEntry, ConfigError, PendingImport, valid_name};
use kurumidroid_daemon::{Client, CommandHandle, Operation, Request, Response};
use kurumidroid_error::{Result, ensure};
use kurumidroid_host::cgroup::ResourceUsage;
use kurumidroid_host::package::ContainerPackage;
use kurumidroid_host::terminal::open_session_pty;
use kurumidroid_runtime::ContainerState;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

#[cfg(target_os = "android")]
const TRANSPORT_NAME: &str = "binder";
#[cfg(target_os = "linux")]
const TRANSPORT_NAME: &str = "uds";

#[cfg(target_os = "android")]
const TRANSPORT_ENDPOINT: &str = "kurumidroid";
#[cfg(target_os = "linux")]
const TRANSPORT_ENDPOINT: &str = kurumidroid_daemon::SOCKET_PATH;

#[cfg(target_os = "android")]
const LEGACY_API_TOKEN_PATH: &str = "/dev/kurumi/api.token";
#[cfg(target_os = "linux")]
const LEGACY_API_TOKEN_PATH: &str = "/var/kurumi/api.token";

const CURRENT_CONFIG_REL: &str = ".kurumidroid/config.json";
const LEGACY_CONFIG_REL: &str = ".kurumi-containerd/config.json";

#[cfg(target_os = "android")]
const DEFAULT_HOME: &str = "/data/adb/kurumidroid";
#[cfg(target_os = "linux")]
const DEFAULT_HOME: &str = "/root";

const MAX_REQUEST_BYTES: usize = 2 * 1024 * 1024;
const MAX_REQUEST_LIMIT: u64 = 2 * 1024 * 1024 + 1;
const MAX_SERVICE_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_TERMINALS: usize = 4;
const MAX_TASKS: usize = 128;

#[derive(Deserialize)]
struct RpcRequest {
    id: u64,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Clone)]
struct Writer(Arc<Mutex<io::BufWriter<io::Stdout>>>);

impl Writer {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(io::BufWriter::new(io::stdout()))))
    }

    fn send_json(&self, value: &Value) -> io::Result<()> {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        serde_json::to_writer(&mut *guard, value)?;
        guard.write_all(b"\n")?;
        guard.flush()
    }

    fn send_ok(&self, id: u64, result: &Value) -> io::Result<()> {
        self.send_json(&json!({ "id": id, "ok": true, "result": result }))
    }

    fn send_error(&self, id: u64, code: &str, message: &str) -> io::Result<()> {
        self.send_json(&json!({
            "id": id,
            "ok": false,
            "error": { "code": code, "message": message },
        }))
    }

    fn send_event(&self, event: &str, data: &Value) {
        let _ = self.send_json(&json!({ "event": event, "data": data }));
    }
}

struct BridgeError {
    code: &'static str,
    message: String,
}

impl BridgeError {
    fn bad(message: impl Into<String>) -> Self {
        Self {
            code: "BAD_REQUEST",
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            code: "NOT_FOUND",
            message: message.into(),
        }
    }

    fn conflict(message: impl Into<String>) -> Self {
        Self {
            code: "CONFLICT",
            message: message.into(),
        }
    }

    fn busy(message: impl Into<String>) -> Self {
        Self {
            code: "BUSY",
            message: message.into(),
        }
    }

    fn internal(error: impl std::fmt::Display) -> Self {
        Self {
            code: "INTERNAL_ERROR",
            message: format!("{error:#}"),
        }
    }
}

type RpcResult = std::result::Result<Value, BridgeError>;

#[derive(Clone, Eq, PartialEq)]
struct RunningMeta {
    pid: i32,
    generation: u64,
    started_at_unix: u64,
}

#[derive(Default)]
struct StatsCache {
    running: BTreeMap<String, RunningMeta>,
    counters: BTreeMap<String, (u64, Instant)>,
}

struct TerminalSession {
    writer: File,
    closed: Arc<AtomicBool>,
}

#[derive(Clone, Serialize)]
struct TaskRecord {
    id: String,
    container: String,
    operation: &'static str,
    status: &'static str,
    phase: &'static str,
    progress: Option<u8>,
    output_path: Option<String>,
    error: Option<String>,
}

struct BridgeState {
    client: Client,
    home: PathBuf,
    registry_path: PathBuf,
    writer: Writer,
    stats: Mutex<StatsCache>,
    terminals: Mutex<HashMap<String, TerminalSession>>,
    mutations: Mutex<HashSet<String>>,
    tasks: Mutex<VecDeque<TaskRecord>>,
}

struct MutationLease {
    state: Arc<BridgeState>,
    name: String,
}

impl Drop for MutationLease {
    fn drop(&mut self) {
        let mut guard = self
            .state
            .mutations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.remove(&self.name);
    }
}

impl BridgeState {
    fn reserve_mutation(
        self: &Arc<Self>,
        name: &str,
    ) -> std::result::Result<MutationLease, BridgeError> {
        validate_container_name(name)?;
        let mut guard = self
            .mutations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.insert(name.to_owned()) {
            return Err(BridgeError::conflict(format!(
                "another operation is already running for container {name}"
            )));
        }
        drop(guard);
        Ok(MutationLease {
            state: Arc::clone(self),
            name: name.to_owned(),
        })
    }

    fn insert_task(&self, record: TaskRecord) -> std::result::Result<(), BridgeError> {
        let mut guard = self
            .tasks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let running = guard.iter().filter(|task| task.status == "running").count();
        if running >= 2 {
            return Err(BridgeError::busy("too many concurrent archive tasks"));
        }
        if guard.len() >= MAX_TASKS {
            let index = guard
                .iter()
                .position(|task| task.status != "running")
                .ok_or_else(|| BridgeError::busy("task history full with active tasks"))?;
            guard.remove(index);
        }
        guard.push_back(record);
        Ok(())
    }

    fn update_task(&self, id: &str, update: impl FnOnce(&mut TaskRecord)) {
        let mut guard = self
            .tasks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(task) = guard.iter_mut().find(|task| task.id == id) {
            update(task);
        }
    }

    fn close_all_terminals(&self) {
        let mut guard = self
            .terminals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (_, session) in guard.drain() {
            session.closed.store(true, Ordering::Release);
        }
    }
}

fn read_process_homes(pid: i32) -> Vec<PathBuf> {
    let mut homes = Vec::new();
    if let Ok(raw) = std::fs::read(format!("/proc/{pid}/environ")) {
        for prefix in [b"KURUMIDROID_HOME=".as_slice(), b"HOME=".as_slice()] {
            for entry in raw.split(|byte| *byte == 0) {
                if let Some(value) = entry.strip_prefix(prefix)
                    && let Ok(text) = std::str::from_utf8(value)
                {
                    let path = PathBuf::from(text);
                    push_unique_home(&mut homes, path);
                }
            }
        }
    }
    if let Ok(cwd) = std::fs::read_link(format!("/proc/{pid}/cwd")) {
        for ancestor in cwd.ancestors() {
            if has_any_registry(ancestor) {
                push_unique_home(&mut homes, ancestor.to_path_buf());
            }
        }
    }
    homes
}

fn has_any_registry(home: &Path) -> bool {
    home.join(CURRENT_CONFIG_REL).is_file() || home.join(LEGACY_CONFIG_REL).is_file()
}

fn push_unique_home(candidates: &mut Vec<PathBuf>, path: PathBuf) {
    if path.is_absolute() && !candidates.contains(&path) {
        candidates.push(path);
    }
}

fn push_unique_registry(candidates: &mut Vec<(PathBuf, PathBuf)>, home: &Path, relative: &str) {
    if !home.is_absolute() {
        return;
    }
    let path = home.join(relative);
    if path.is_file() && !candidates.iter().any(|(_, existing)| existing == &path) {
        candidates.push((home.to_path_buf(), path));
    }
}

fn resolve_app_home() -> PathBuf {
    for key in ["KURUMIDROID_HOME", "HOME"] {
        if let Some(value) = std::env::var_os(key) {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                return path;
            }
        }
    }
    PathBuf::from(DEFAULT_HOME)
}

fn platform_fallback_homes() -> Vec<PathBuf> {
    let mut homes = Vec::new();
    #[cfg(target_os = "android")]
    for fallback in [
        "/data/adb/kurumidroid",
        "/data/adb/kurumi-containerd",
        "/data/adb",
        "/data/data/com.termux/files/home",
        "/data/user/0/com.termux/files/home",
        "/root",
        "/data/local/tmp",
    ] {
        let path = PathBuf::from(fallback);
        if has_any_registry(&path) {
            push_unique_home(&mut homes, path);
        }
    }

    #[cfg(target_os = "linux")]
    {
        let root_home = PathBuf::from("/root");
        if has_any_registry(&root_home) {
            push_unique_home(&mut homes, root_home);
        }
        if let Ok(entries) = std::fs::read_dir("/home") {
            for entry in entries.flatten() {
                let path = entry.path();
                if has_any_registry(&path) {
                    push_unique_home(&mut homes, path);
                }
            }
        }
    }
    homes
}

fn candidate_homes_for_running_daemon(
    app_home: &Path,
    daemon_pid: Option<i32>,
    running: &[ContainerState],
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(pid) = daemon_pid {
        for home in read_process_homes(pid) {
            push_unique_home(&mut candidates, home);
        }
    }

    for state in running {
        for ancestor in state.rootfs.ancestors() {
            if has_any_registry(ancestor) {
                push_unique_home(&mut candidates, ancestor.to_path_buf());
            }
        }
    }

    push_unique_home(&mut candidates, app_home.to_path_buf());

    for home in platform_fallback_homes() {
        push_unique_home(&mut candidates, home);
    }

    candidates
}

fn candidate_registries_from_homes(
    homes: &[PathBuf],
    prefer_legacy: bool,
) -> Vec<(PathBuf, PathBuf)> {
    let order = if prefer_legacy {
        [LEGACY_CONFIG_REL, CURRENT_CONFIG_REL]
    } else {
        [CURRENT_CONFIG_REL, LEGACY_CONFIG_REL]
    };
    let mut registries = Vec::new();
    for home in homes {
        for rel in order {
            push_unique_registry(&mut registries, home, rel);
        }
    }
    registries
}

fn select_bridge_location(
    app_home: &Path,
    daemon_was_running: bool,
    daemon_pid: Option<i32>,
    prefer_legacy: bool,
    running: &[ContainerState],
) -> (PathBuf, PathBuf) {
    let default_location = (app_home.to_path_buf(), app_home.join(CURRENT_CONFIG_REL));
    if !daemon_was_running {
        return default_location;
    }

    let homes = candidate_homes_for_running_daemon(app_home, daemon_pid, running);
    let candidates = candidate_registries_from_homes(&homes, prefer_legacy);
    let preferred_rel = if prefer_legacy {
        LEGACY_CONFIG_REL
    } else {
        CURRENT_CONFIG_REL
    };

    if !running.is_empty() {
        let running_names: HashSet<&str> =
            running.iter().map(|state| state.name.as_str()).collect();
        let mut best: Option<((usize, bool, usize), (PathBuf, PathBuf))> = None;
        for (home, registry_path) in &candidates {
            let Ok(entries) = ConfigEntry::list_at(registry_path) else {
                continue;
            };
            let matches = entries
                .iter()
                .filter(|entry| running_names.contains(entry.name.as_str()))
                .count();
            if matches > 0 {
                let score = (
                    matches,
                    registry_path.ends_with(preferred_rel),
                    entries.len(),
                );
                if best
                    .as_ref()
                    .is_none_or(|(best_score, _)| score > *best_score)
                {
                    best = Some((score, (home.clone(), registry_path.clone())));
                }
            }
        }
        if let Some((_, chosen)) = best {
            return chosen;
        }
    }

    for (home, registry_path) in candidates {
        if let Ok(entries) = ConfigEntry::list_at(&registry_path)
            && !entries.is_empty()
        {
            return (home, registry_path);
        }
    }

    default_location
}

fn current_endpoint(client: &Client) -> &'static str {
    client
        .peer()
        .ok()
        .flatten()
        .map_or(TRANSPORT_ENDPOINT, |peer| peer.endpoint)
}

/// Runs the root-verified JSON-RPC stdio bridge for the native app.
///
/// Connects to the running daemon over UDS or Binder, automatically starting
/// the daemon with `executable` when none is running.
///
/// # Errors
/// Returns an error if the process is not root, the daemon cannot be reached or
/// started, or stdio fails.
pub fn run(executable: &Path, verbose: bool) -> Result<()> {
    let euid = effective_uid();
    ensure!(
        euid == 0,
        "app bridge requires root privileges (expected euid=0, got euid={euid})"
    );
    let app_home = resolve_app_home();
    let _ = std::fs::create_dir_all(&app_home);

    let client = Client::new(executable, verbose);
    let daemon_was_running = client.is_available();
    let Response::Containers(initial_states) = client.request(&Request {
        config: None,
        operation: Operation::List,
    })?
    else {
        kurumidroid_error::bail!("unexpected daemon list response");
    };
    let peer = client.peer().ok().flatten();
    let daemon_pid = peer
        .map(|info| info.pid)
        .or_else(|| client.daemon_status().ok().map(|status| status.pid));
    let endpoint = peer.map_or(TRANSPORT_ENDPOINT, |info| info.endpoint);
    let prefer_legacy = endpoint != TRANSPORT_ENDPOINT;
    let (home, registry_path) = select_bridge_location(
        &app_home,
        daemon_was_running,
        daemon_pid,
        prefer_legacy,
        &initial_states,
    );
    let _ = std::fs::create_dir_all(&home);

    let state = Arc::new(BridgeState {
        client,
        home,
        registry_path,
        writer: Writer::new(),
        stats: Mutex::new(StatsCache::default()),
        terminals: Mutex::new(HashMap::new()),
        mutations: Mutex::new(HashSet::new()),
        tasks: Mutex::new(VecDeque::new()),
    });

    state.writer.send_event(
        "bridge.ready",
        &json!({
            "euid": euid,
            "transport": TRANSPORT_NAME,
            "endpoint": endpoint,
            "home": state.home.to_string_lossy(),
        }),
    );

    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader
            .by_ref()
            .take(MAX_REQUEST_LIMIT)
            .read_line(&mut line)?;
        if read == 0 {
            break;
        }
        if read > MAX_REQUEST_BYTES {
            let _ = state
                .writer
                .send_error(0, "BAD_REQUEST", "bridge request exceeds 2 MiB limit");
            // Drain the remainder of the oversized line if needed.
            if !line.ends_with('\n') {
                let mut discard = String::new();
                let _ = reader.read_line(&mut discard);
            }
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let request: RpcRequest = match serde_json::from_str(trimmed) {
            Ok(req) => req,
            Err(error) => {
                let _ = state.writer.send_error(
                    0,
                    "BAD_REQUEST",
                    &format!("invalid JSON-RPC request: {error}"),
                );
                continue;
            }
        };
        let result = dispatch(&state, &request.method, request.params);
        let write_result = match result {
            Ok(value) => state.writer.send_ok(request.id, &value),
            Err(error) => state
                .writer
                .send_error(request.id, error.code, &error.message),
        };
        if write_result.is_err() {
            break;
        }
    }

    state.close_all_terminals();
    Ok(())
}

fn dispatch(state: &Arc<BridgeState>, method: &str, params: Value) -> RpcResult {
    match method {
        "handshake" => Ok(handle_handshake(state)),
        "daemon.status" => Ok(handle_daemon_status(state)),
        "daemon.reload" => handle_daemon_reload(state, params),
        "system.check" => handle_system_check(state),
        "containers.list" => handle_containers_list(state),
        "containers.info" => handle_container_op(state, params, Operation::Info),
        "containers.pid" => handle_container_op(state, params, Operation::Pid),
        "containers.start" => {
            handle_container_op(state, params, Operation::Start { foreground: false })
        }
        "containers.stop" => handle_container_op(state, params, Operation::Stop),
        "containers.restart" => {
            handle_container_op(state, params, Operation::Restart { foreground: false })
        }
        "containers.stats" => handle_containers_stats(state, params),
        "configs.read" => handle_config_read(state, params),
        "configs.validate" => handle_config_validate(state, params),
        "configs.create" => handle_config_create(state, params),
        "configs.update" => handle_config_update(state, params),
        "configs.delete" => handle_config_delete(state, params),
        "services.run" => handle_services_run(state, params),
        "terminal.open" => handle_terminal_open(state, params),
        "terminal.write" => handle_terminal_write(state, params),
        "terminal.resize" => handle_terminal_resize(state, params),
        "terminal.close" => handle_terminal_close(state, params),
        "archives.install" => handle_archive_install(state, params),
        "archives.backup" => handle_archive_backup(state, params),
        "archives.export" => handle_archive_export(state, params),
        "archives.inspect" => handle_archive_inspect(params),
        "archives.import" => handle_archive_import(state, params),
        "tasks.list" => handle_tasks_list(state),
        "tasks.detail" => handle_tasks_detail(state, params),
        "logs.read" => handle_logs_read(state, params),
        _ => Err(BridgeError::bad(format!("unknown bridge method: {method}"))),
    }
}

fn validate_container_name(name: &str) -> std::result::Result<(), BridgeError> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(BridgeError::bad(format!("invalid container name: {name}")))
    }
}

fn list_configured_entries(state: &BridgeState) -> Vec<ConfigEntry> {
    let mut entries = match ConfigEntry::list_at(&state.registry_path) {
        Ok(items) => items,
        Err(error) => {
            tracing::warn!(
                %error,
                path = %state.registry_path.display(),
                "failed to read container registry; continuing with live daemon state"
            );
            Vec::new()
        }
    };
    let current_path = state.home.join(CURRENT_CONFIG_REL);
    if current_path != state.registry_path
        && let Ok(extra) = ConfigEntry::list_at(&current_path)
    {
        let mut names: HashSet<String> = entries.iter().map(|entry| entry.name.clone()).collect();
        for entry in extra {
            if names.insert(entry.name.clone()) {
                entries.push(entry);
            }
        }
    }
    entries
}

fn find_entry_in_path(path: &Path, name: &str) -> Option<ConfigEntry> {
    if !path.is_file() {
        return None;
    }
    ConfigEntry::list_at(path)
        .ok()?
        .into_iter()
        .find(|entry| entry.name == name)
}

fn find_entry(state: &BridgeState, name: &str) -> std::result::Result<ConfigEntry, BridgeError> {
    validate_container_name(name)?;
    if let Some(entry) = list_configured_entries(state)
        .into_iter()
        .find(|entry| entry.name == name)
    {
        return Ok(entry);
    }
    let prefer_legacy = current_endpoint(&state.client) != TRANSPORT_ENDPOINT;
    let rels = if prefer_legacy {
        [LEGACY_CONFIG_REL, CURRENT_CONFIG_REL]
    } else {
        [CURRENT_CONFIG_REL, LEGACY_CONFIG_REL]
    };
    if let Ok(live) = running_states(&state.client)
        && let Some(active) = live.get(name)
    {
        for ancestor in active.rootfs.ancestors() {
            for rel in rels {
                if let Some(entry) = find_entry_in_path(&ancestor.join(rel), name) {
                    return Ok(entry);
                }
            }
        }
    }
    for home in platform_fallback_homes() {
        for rel in rels {
            if let Some(entry) = find_entry_in_path(&home.join(rel), name) {
                return Ok(entry);
            }
        }
    }
    Err(BridgeError::not_found(format!(
        "container {name} not found"
    )))
}

fn daemon_request(
    client: &Client,
    config: Option<Config>,
    operation: Operation,
) -> std::result::Result<Response, BridgeError> {
    client
        .request(&Request { config, operation })
        .map_err(BridgeError::internal)
}

fn running_states(
    client: &Client,
) -> std::result::Result<BTreeMap<String, ContainerState>, BridgeError> {
    let Response::Containers(states) = daemon_request(client, None, Operation::List)? else {
        return Err(BridgeError::internal("unexpected daemon list response"));
    };
    Ok(states
        .into_iter()
        .map(|state| (state.name.clone(), state))
        .collect())
}

fn running_meta(state: &ContainerState) -> RunningMeta {
    RunningMeta {
        pid: state.init_pid,
        generation: state.generation,
        started_at_unix: state.started_at_unix,
    }
}

fn live_container_info_json(state: &ContainerState) -> Value {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    json!({
        "name": state.name,
        "active": true,
        "pid": state.init_pid,
        "uuid": state.uuid,
        "isolation": state.isolation,
        "init_system": state.init_system,
        "generation": state.generation,
        "uptime_seconds": now.saturating_sub(state.started_at_unix),
        "memory_kb": null,
        "processes": null,
    })
}

fn handle_handshake(state: &BridgeState) -> Value {
    let available = state.client.is_available();
    let status = state.client.daemon_status().ok();
    let endpoint = current_endpoint(&state.client);
    json!({
        "os": std::env::consts::OS,
        "transport": TRANSPORT_NAME,
        "endpoint": endpoint,
        "euid": effective_uid(),
        "root_verified": true,
        "version": env!("CARGO_PKG_VERSION"),
        "daemon_available": available,
        "daemon_status": status,
        "home": state.home.to_string_lossy(),
    })
}

fn handle_daemon_status(state: &BridgeState) -> Value {
    let available = state.client.is_available();
    let status = state.client.daemon_status().ok();
    let endpoint = current_endpoint(&state.client);
    json!({
        "available": available,
        "read_only": false,
        "version": env!("CARGO_PKG_VERSION"),
        "transport": TRANSPORT_NAME,
        "endpoint": endpoint,
        "euid": effective_uid(),
        "root_verified": true,
        "status": status,
    })
}

fn handle_daemon_reload(state: &BridgeState, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        #[serde(default = "default_reload_mode")]
        mode: String,
    }
    fn default_reload_mode() -> String {
        "auto".to_owned()
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    match params.mode.as_str() {
        "check" => {
            let (status, target) = state
                .client
                .live_reload(true)
                .map_err(BridgeError::internal)?;
            Ok(json!({ "kind": "check", "status": status, "target": target }))
        }
        "live" => {
            let (status, target) = state
                .client
                .live_reload(false)
                .map_err(BridgeError::internal)?;
            Ok(json!({ "kind": "live", "status": status, "target": target }))
        }
        "cold" => {
            state
                .client
                .reload_daemon()
                .map_err(BridgeError::internal)?;
            Ok(json!({ "kind": "cold", "status": state.client.daemon_status().ok() }))
        }
        "auto" => {
            let upgrade = state
                .client
                .reload_or_restart()
                .map_err(BridgeError::internal)?;
            match upgrade {
                Some((status, target)) => {
                    Ok(json!({ "kind": "live", "status": status, "target": target }))
                }
                None => Ok(json!({
                    "kind": "ready",
                    "status": state.client.daemon_status().ok(),
                })),
            }
        }
        other => Err(BridgeError::bad(format!("invalid reload mode: {other}"))),
    }
}

fn handle_system_check(state: &BridgeState) -> RpcResult {
    let Response::Check(report) = daemon_request(&state.client, None, Operation::Check)? else {
        return Err(BridgeError::internal("unexpected daemon check response"));
    };
    Ok(json!({
        "host": std::env::consts::OS,
        "required_namespaces_available": report.required_namespaces_available(),
        "capabilities": report.capabilities,
    }))
}

fn handle_containers_list(state: &BridgeState) -> RpcResult {
    let entries = list_configured_entries(state);
    let states = running_states(&state.client)?;
    let mut seen: HashSet<&str> = HashSet::with_capacity(entries.len());
    let mut items: Vec<Value> = entries
        .iter()
        .map(|entry| {
            seen.insert(entry.name.as_str());
            let active = states.get(&entry.name);
            json!({
                "name": entry.name,
                "active": active.is_some(),
                "pid": active.map(|meta| meta.init_pid),
            })
        })
        .collect();
    for (name, live) in &states {
        if !seen.contains(name.as_str()) {
            items.push(json!({
                "name": name,
                "active": true,
                "pid": live.init_pid,
            }));
        }
    }
    Ok(Value::Array(items))
}

fn handle_container_op(state: &Arc<BridgeState>, params: Value, operation: Operation) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        name: String,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    let _lease = matches!(
        operation,
        Operation::Start { .. } | Operation::Restart { .. } | Operation::Stop
    )
    .then(|| state.reserve_mutation(&params.name))
    .transpose()?;
    let selected = match find_entry(state, &params.name) {
        Ok(entry) => entry,
        Err(error) => {
            if matches!(operation, Operation::Info | Operation::Pid)
                && let Some(live) = running_states(&state.client)?.get(&params.name)
            {
                return Ok(match operation {
                    Operation::Info => live_container_info_json(live),
                    Operation::Pid => json!({ "name": params.name, "pid": live.init_pid }),
                    _ => unreachable!(),
                });
            }
            return Err(error);
        }
    };
    let config = if matches!(
        operation,
        Operation::Start { .. } | Operation::Restart { .. }
    ) {
        if selected
            .load_config()
            .map_err(BridgeError::internal)?
            .container
            .foreground
        {
            return Err(BridgeError::conflict(
                "foreground startup requires an interactive terminal",
            ));
        }
        selected.load_persistent().map_err(BridgeError::internal)?
    } else {
        selected.load_config().map_err(BridgeError::internal)?
    };
    if matches!(
        operation,
        Operation::Pid | Operation::Stop | Operation::Start { .. }
    ) && running_states(&state.client)?.contains_key(&params.name)
        == matches!(operation, Operation::Start { .. })
    {
        return Err(BridgeError::conflict(format!(
            "container {} state conflicts with requested operation",
            params.name
        )));
    }
    match daemon_request(&state.client, Some(config), operation)? {
        Response::Info(info) => Ok(json!({
            "name": info.name,
            "active": info.active,
            "pid": info.init_pid,
            "uuid": info.uuid,
            "isolation": info.isolation,
            "init_system": info.init_system,
            "generation": info.generation,
            "uptime_seconds": info.uptime_seconds,
            "memory_kb": info.memory_kb,
            "processes": info.processes,
        })),
        Response::Pid(pid) => Ok(json!({ "name": params.name, "pid": pid })),
        Response::Started { state, .. } => {
            Ok(json!({ "name": params.name, "active": true, "pid": state.init_pid }))
        }
        Response::Done => Ok(json!({ "name": params.name, "active": false })),
        _ => Err(BridgeError::internal("unexpected daemon response")),
    }
}

fn usage_percent(used: f64, total: f64) -> Option<f64> {
    if total > 0.0 {
        Some(100.0 * used / total)
    } else {
        None
    }
}

fn format_metric(
    name: &str,
    usage: &ResourceUsage,
    cpu: Option<f64>,
    uptime: Option<u64>,
) -> Value {
    let percent = usage
        .memory_bytes
        .zip(usage.memory_limit)
        .and_then(|(used, limit)| {
            #[allow(clippy::cast_precision_loss)]
            usage_percent(used as f64, limit as f64)
        });
    json!({
        "name": name,
        "active": uptime.is_some(),
        "uptime_seconds": uptime,
        "cpu": {
            "usage_percent": cpu,
            "usage_usec": usage.cpu_usec,
            "quota_usec": usage.quota_usec,
            "period_usec": usage.period_usec,
        },
        "memory": {
            "usage_bytes": usage.memory_bytes,
            "limit_bytes": usage.memory_limit,
            "usage_percent": percent,
        },
        "swap": {
            "usage_bytes": usage.swap_bytes,
            "limit_bytes": usage.swap_limit,
        },
        "pids": {
            "current": usage.pids,
            "limit": usage.pids_limit,
        },
        "io": {
            "read_bytes": usage.read_bytes,
            "write_bytes": usage.write_bytes,
        },
    })
}

fn sample_container_metric(
    state: &BridgeState,
    cache: &StatsCache,
    next_counters: &mut BTreeMap<String, (u64, Instant)>,
    name: &str,
    entry: Option<&ConfigEntry>,
    active: Option<&RunningMeta>,
    now: u64,
) -> Value {
    let usage = active
        .and_then(|_| {
            let config = entry?.load_config().ok()?;
            match daemon_request(&state.client, Some(config), Operation::Stats) {
                Ok(Response::Stats(usage)) => Some(usage),
                _ => None,
            }
        })
        .unwrap_or_default();
    let sampled = Instant::now();
    let baseline = if cache.running.get(name) == active {
        cache.counters.get(name).copied()
    } else {
        None
    };
    let cpu = usage.cpu_usec.and_then(|current| {
        next_counters.insert(name.to_owned(), (current, sampled));
        let (before, time) = baseline?;
        let elapsed = sampled.duration_since(time).as_secs_f64();
        let used = Duration::from_micros(current.checked_sub(before)?);
        usage_percent(used.as_secs_f64(), elapsed)
    });
    format_metric(
        name,
        &usage,
        cpu,
        active.map(|meta| now.saturating_sub(meta.started_at_unix)),
    )
}

fn handle_containers_stats(state: &BridgeState, params: Value) -> RpcResult {
    #[derive(Default, Deserialize)]
    struct Params {
        name: Option<String>,
    }
    let params: Params = if params.is_null() {
        Params::default()
    } else {
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?
    };
    if let Some(name) = params.name.as_deref() {
        validate_container_name(name)?;
    }

    let entries = list_configured_entries(state);
    let running: BTreeMap<String, RunningMeta> = running_states(&state.client)?
        .into_iter()
        .map(|(name, item)| (name, running_meta(&item)))
        .collect();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(BridgeError::internal)?
        .as_secs();

    let mut cache = state
        .stats
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut metrics = BTreeMap::new();
    let mut next_counters = BTreeMap::new();

    for entry in entries {
        let active = running.get(&entry.name);
        let metric = sample_container_metric(
            state,
            &cache,
            &mut next_counters,
            &entry.name,
            Some(&entry),
            active,
            now,
        );
        metrics.insert(entry.name, metric);
    }

    for (name, meta) in &running {
        if !metrics.contains_key(name) {
            let fallback = find_entry(state, name).ok();
            let metric = sample_container_metric(
                state,
                &cache,
                &mut next_counters,
                name,
                fallback.as_ref(),
                Some(meta),
                now,
            );
            metrics.insert(name.clone(), metric);
        }
    }

    cache.running = running;
    cache.counters = next_counters;
    drop(cache);

    match params.name {
        Some(name) => metrics
            .remove(&name)
            .ok_or_else(|| BridgeError::not_found(format!("container {name} not found"))),
        None => Ok(Value::Array(metrics.into_values().collect())),
    }
}

fn config_entry_for_state(
    state: &BridgeState,
    name: String,
) -> std::result::Result<ConfigEntry, BridgeError> {
    ConfigEntry::at_path(&state.registry_path, name).map_err(|e| BridgeError::bad(e.to_string()))
}

fn handle_config_read(state: &BridgeState, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        name: String,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    let selected =
        find_entry(state, &params.name).or_else(|_| config_entry_for_state(state, params.name))?;
    selected
        .source()
        .map_err(BridgeError::internal)?
        .ok_or_else(|| BridgeError::not_found("configuration not found"))
}

fn handle_config_validate(state: &BridgeState, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        name: String,
        source: String,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    let selected = config_entry_for_state(state, params.name)?;
    let error = selected
        .validate_source(&params.source)
        .err()
        .map(|err| err.to_string());
    Ok(json!({ "valid": error.is_none(), "error": error }))
}

fn handle_config_edit(
    state: &Arc<BridgeState>,
    name: String,
    previous: Option<&Value>,
    source: Option<&str>,
) -> RpcResult {
    let _lease = state.reserve_mutation(&name)?;
    let selected = config_entry_for_state(state, name)?;
    if running_states(&state.client)?.contains_key(&selected.name) {
        return Err(BridgeError::conflict(format!(
            "stop container {} before editing its configuration",
            selected.name
        )));
    }
    match selected.edit(previous, source) {
        Ok(true) => Ok(json!({ "valid": true, "name": selected.name })),
        Ok(false) => Err(BridgeError::conflict(
            "configuration changed concurrently; reload and retry",
        )),
        Err(ConfigError::Invalid(error)) => Ok(json!({ "valid": false, "error": error })),
        Err(error) => Err(BridgeError::internal(error)),
    }
}

fn handle_config_create(state: &Arc<BridgeState>, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        name: String,
        source: String,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    handle_config_edit(state, params.name, None, Some(&params.source))
}

fn handle_config_update(state: &Arc<BridgeState>, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        name: String,
        previous: Value,
        source: String,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    handle_config_edit(
        state,
        params.name,
        Some(&params.previous),
        Some(&params.source),
    )
}

fn handle_config_delete(state: &Arc<BridgeState>, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        name: String,
        previous: Value,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    handle_config_edit(state, params.name, Some(&params.previous), None)
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum ServiceManager {
    #[default]
    Servicectl,
    OpenRc,
    Systemd,
}

#[derive(Deserialize, Serialize)]
struct ServiceUnit {
    unit: String,
    #[serde(alias = "active")]
    runtime_state: String,
    #[serde(default)]
    enabled_state: String,
    description: Option<String>,
}

fn valid_unit(name: &str) -> bool {
    name.len() <= 255
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._@:-".contains(&b))
}

struct CapturedOutput {
    status: i32,
    output: String,
}

fn capture_command(
    state: &BridgeState,
    name: &str,
    args: &[&str],
) -> std::result::Result<CapturedOutput, BridgeError> {
    let selected = find_entry(state, name)?;
    if !running_states(&state.client)?.contains_key(name) {
        return Err(BridgeError::conflict(format!(
            "container {name} is not running"
        )));
    }
    let config = selected.load_config().map_err(BridgeError::internal)?;
    let input = File::open("/dev/null").map_err(BridgeError::internal)?;
    let (mut reader, writer) = UnixStream::pair().map_err(BridgeError::internal)?;
    set_nonblocking(reader.as_fd()).map_err(BridgeError::internal)?;

    let command = state
        .client
        .start_command(
            &Request {
                config: Some(config),
                operation: Operation::Run {
                    command: args.iter().map(|arg| (*arg).to_owned()).collect(),
                },
            },
            [input.as_fd(), writer.as_fd(), writer.as_fd()],
        )
        .map_err(BridgeError::internal)?;
    drop(writer);
    drop(input);

    let deadline = Instant::now() + Duration::from_secs(45);
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(BridgeError {
                code: "TIMEOUT",
                message: "service command timed out after 45s".to_owned(),
            });
        }
        let wait_ms = i32::try_from(remaining.as_millis().min(200)).unwrap_or(200);
        match poll([(reader.as_fd(), PollEvents::READABLE)], wait_ms) {
            Ok([events]) if events.intersects(PollEvents::READABLE | PollEvents::HANGUP) => {
                match reader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        if bytes.len() + n > MAX_SERVICE_OUTPUT_BYTES {
                            return Err(BridgeError::internal("service output exceeds 256 KiB"));
                        }
                        bytes.extend_from_slice(&chunk[..n]);
                    }
                    Err(error) if is_would_block(&error) || is_interrupted(&error) => {}
                    Err(error) => return Err(BridgeError::internal(error)),
                }
            }
            Ok(_) => {}
            Err(error) if is_interrupted(&error) => {}
            Err(error) => return Err(BridgeError::internal(error)),
        }
    }

    let status = command.finish().map_err(BridgeError::internal)?;
    Ok(CapturedOutput {
        status,
        output: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

fn parse_systemd_units(
    runtime: &str,
    startup: &str,
) -> std::result::Result<Vec<ServiceUnit>, BridgeError> {
    #[derive(Deserialize)]
    struct UnitFile {
        unit_file: String,
        state: String,
    }
    let mut units: Vec<ServiceUnit> = serde_json::from_str(runtime)
        .map_err(|_| BridgeError::internal("unexpected systemd list-units output"))?;
    let files: Vec<UnitFile> = serde_json::from_str(startup)
        .map_err(|_| BridgeError::internal("unexpected systemd list-unit-files output"))?;
    let mut states: HashMap<_, _> = files
        .into_iter()
        .map(|file| (file.unit_file, file.state))
        .collect();
    for unit in &mut units {
        unit.enabled_state = states
            .remove(&unit.unit)
            .unwrap_or_else(|| "unknown".to_owned());
    }
    units.extend(states.into_iter().map(|(unit, enabled_state)| ServiceUnit {
        unit,
        runtime_state: "inactive".to_owned(),
        enabled_state,
        description: None,
    }));
    units.retain(|unit| unit.unit.ends_with(".service") && valid_unit(&unit.unit));
    Ok(units)
}

fn parse_openrc_units(
    runtime: &str,
    startup: &str,
) -> std::result::Result<Vec<ServiceUnit>, BridgeError> {
    let (_, default_section) = startup
        .split_once("[default]")
        .ok_or_else(|| BridgeError::internal("unexpected OpenRC default runlevel output"))?;
    let enabled: HashSet<_> = default_section
        .lines()
        .take_while(|line| !line.trim_start().starts_with('['))
        .filter_map(|line| line.split_once('=').map(|(name, _)| name.trim()))
        .collect();
    let mut units = Vec::new();
    for line in runtime.lines().filter(|line| !line.trim().is_empty()) {
        let (name, value) = line
            .split_once('=')
            .ok_or_else(|| BridgeError::internal("unexpected OpenRC servicelist output"))?;
        let name = name.trim();
        let state = value
            .split_whitespace()
            .next()
            .ok_or_else(|| BridgeError::internal("missing OpenRC service state"))?;
        if valid_unit(name) {
            units.push(ServiceUnit {
                unit: name.to_owned(),
                runtime_state: state.to_owned(),
                enabled_state: if enabled.contains(name) {
                    "enabled"
                } else {
                    "disabled"
                }
                .to_owned(),
                description: None,
            });
        }
    }
    Ok(units)
}

fn list_services(state: &BridgeState, name: &str, manager: ServiceManager) -> RpcResult {
    match manager {
        ServiceManager::Servicectl => {
            let captured = capture_command(state, name, &["servicectl", "list", "--json"])?;
            Ok(json!({ "status": captured.status, "output": captured.output }))
        }
        ServiceManager::OpenRc => {
            let runtime = capture_command(
                state,
                name,
                &["rc-status", "--format", "ini", "--servicelist"],
            )?;
            if runtime.status != 0 {
                return Ok(json!({ "status": runtime.status, "output": runtime.output }));
            }
            let startup =
                capture_command(state, name, &["rc-status", "--format", "ini", "default"])?;
            if startup.status != 0 {
                return Ok(json!({ "status": startup.status, "output": startup.output }));
            }
            let mut units = parse_openrc_units(&runtime.output, &startup.output)?;
            units.sort_unstable_by(|a, b| a.unit.cmp(&b.unit));
            Ok(json!({ "status": 0, "output": "", "units": units }))
        }
        ServiceManager::Systemd => {
            let runtime = capture_command(
                state,
                name,
                &[
                    "systemctl",
                    "--system",
                    "--no-pager",
                    "--no-legend",
                    "--output=json",
                    "--type=service",
                    "--all",
                    "list-units",
                ],
            )?;
            if runtime.status != 0 {
                return Ok(json!({ "status": runtime.status, "output": runtime.output }));
            }
            let startup = capture_command(
                state,
                name,
                &[
                    "systemctl",
                    "--system",
                    "--no-pager",
                    "--no-legend",
                    "--output=json",
                    "--type=service",
                    "list-unit-files",
                ],
            )?;
            if startup.status != 0 {
                return Ok(json!({ "status": startup.status, "output": startup.output }));
            }
            let mut units = parse_systemd_units(&runtime.output, &startup.output)?;
            units.sort_unstable_by(|a, b| a.unit.cmp(&b.unit));
            Ok(json!({ "status": 0, "output": "", "units": units }))
        }
    }
}

fn handle_services_run(state: &BridgeState, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        name: String,
        #[serde(default)]
        manager: ServiceManager,
        action: String,
        unit: Option<String>,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;

    if params.action == "list" && params.unit.is_none() {
        return list_services(state, &params.name, params.manager);
    }

    let action = params.action.as_str();
    if !matches!(
        action,
        "status" | "start" | "stop" | "restart" | "enable" | "disable"
    ) {
        return Err(BridgeError::bad(format!(
            "unsupported service action: {action}"
        )));
    }
    let unit = params
        .unit
        .as_deref()
        .filter(|value| valid_unit(value))
        .ok_or_else(|| BridgeError::bad("invalid or missing service unit"))?;
    let command: Vec<&str> = match (params.manager, action) {
        (ServiceManager::Servicectl, "status") => vec!["servicectl", "status", unit, "--json"],
        (ServiceManager::Servicectl, _) => vec!["servicectl", action, unit],
        (ServiceManager::OpenRc, "enable") => vec!["rc-update", "add", unit, "default"],
        (ServiceManager::OpenRc, "disable") => vec!["rc-update", "del", unit, "default"],
        (ServiceManager::OpenRc, _) => vec!["rc-service", unit, action],
        (ServiceManager::Systemd, _) if unit.ends_with(".service") => vec![
            "systemctl",
            "--system",
            "--no-ask-password",
            "--no-pager",
            "--full",
            action,
            "--",
            unit,
        ],
        (ServiceManager::Systemd, _) => {
            return Err(BridgeError::bad("systemd units must end in .service"));
        }
    };
    let captured = capture_command(state, &params.name, &command)?;
    Ok(json!({ "status": captured.status, "output": captured.output }))
}

fn validate_window_size(rows: u16, columns: u16) -> std::result::Result<WindowSize, BridgeError> {
    if !(1..=512).contains(&rows) || !(2..=1024).contains(&columns) {
        return Err(BridgeError::bad("terminal dimensions out of range"));
    }
    Ok(WindowSize {
        rows,
        columns,
        ..WindowSize::default()
    })
}

fn handle_terminal_open(state: &Arc<BridgeState>, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        name: String,
        rows: u16,
        columns: u16,
        user: Option<String>,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    let window = validate_window_size(params.rows, params.columns)?;
    let selected = find_entry(state, &params.name)?;
    if !running_states(&state.client)?.contains_key(&params.name) {
        return Err(BridgeError::conflict(format!(
            "container {} is not running",
            params.name
        )));
    }
    let config = selected.load_config().map_err(BridgeError::internal)?;

    {
        let sessions = state
            .terminals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if sessions.len() >= MAX_TERMINALS {
            return Err(BridgeError::busy("maximum concurrent terminals reached"));
        }
    }

    let pty = open_session_pty(Some(window)).map_err(BridgeError::internal)?;
    set_nonblocking(pty.master.as_fd()).map_err(BridgeError::internal)?;
    let login = Operation::Enter {
        user: params.user.unwrap_or_else(|| "root".to_owned()),
        shell: None,
    };
    let command = state
        .client
        .start_command(
            &Request {
                config: Some(config),
                operation: login,
            },
            [pty.slave.as_fd(); 3],
        )
        .map_err(BridgeError::internal)?;
    drop(pty.slave);

    let writer_fd = pty.master.try_clone().map_err(BridgeError::internal)?;
    let id = Uuid::new_v4().to_string();
    let closed = Arc::new(AtomicBool::new(false));
    {
        let mut sessions = state
            .terminals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        sessions.insert(
            id.clone(),
            TerminalSession {
                writer: File::from(writer_fd),
                closed: Arc::clone(&closed),
            },
        );
    }

    spawn_terminal_reader(
        Arc::clone(state),
        id.clone(),
        File::from(pty.master),
        closed,
        command,
    );

    Ok(json!({ "id": id }))
}

fn spawn_terminal_reader(
    reader_state: Arc<BridgeState>,
    session_id: String,
    mut master: File,
    closed: Arc<AtomicBool>,
    command: CommandHandle,
) {
    thread::spawn(move || {
        let mut buffer = [0_u8; 4096];
        loop {
            if closed.load(Ordering::Acquire) {
                break;
            }
            match poll([(master.as_fd(), PollEvents::READABLE)], 100) {
                Ok([events]) if events.intersects(PollEvents::READABLE | PollEvents::HANGUP) => {
                    match master.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(n) => {
                            reader_state.writer.send_event(
                                "terminal.output",
                                &json!({
                                    "id": session_id,
                                    "data_b64": base64_encode(&buffer[..n]),
                                }),
                            );
                        }
                        Err(error) if is_would_block(&error) || is_interrupted(&error) => {}
                        Err(error) if is_io_error(&error) => break,
                        Err(_) => break,
                    }
                }
                Ok(_) => {}
                Err(error) if is_interrupted(&error) => {}
                Err(_) => break,
            }
        }
        drop(master);
        let was_closed = closed.load(Ordering::Acquire);
        {
            let mut sessions = reader_state
                .terminals
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            sessions.remove(&session_id);
        }
        let status = if was_closed {
            None
        } else {
            command.finish().ok()
        };
        reader_state.writer.send_event(
            "terminal.exit",
            &json!({
                "id": session_id,
                "status": status,
            }),
        );
    });
}

fn handle_terminal_write(state: &BridgeState, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        id: String,
        data_b64: String,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    let bytes = base64_decode(&params.data_b64).map_err(BridgeError::bad)?;
    if bytes.is_empty() || bytes.len() > 8192 {
        return Err(BridgeError::bad("terminal write payload out of range"));
    }
    let mut sessions = state
        .terminals
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let session = sessions
        .get_mut(&params.id)
        .ok_or_else(|| BridgeError::not_found("terminal session not found"))?;
    let mut rest = bytes.as_slice();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !rest.is_empty() {
        match session.writer.write(rest) {
            Ok(0) => return Err(BridgeError::internal("terminal master closed")),
            Ok(n) => rest = &rest[n..],
            Err(error) if is_would_block(&error) || is_interrupted(&error) => {
                if Instant::now() >= deadline {
                    return Err(BridgeError {
                        code: "TIMEOUT",
                        message: "terminal write timed out".to_owned(),
                    });
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(BridgeError::internal(error)),
        }
    }
    drop(sessions);
    Ok(json!(true))
}

fn handle_terminal_resize(state: &BridgeState, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        id: String,
        rows: u16,
        columns: u16,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    let window = validate_window_size(params.rows, params.columns)?;
    let sessions = state
        .terminals
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let session = sessions
        .get(&params.id)
        .ok_or_else(|| BridgeError::not_found("terminal session not found"))?;
    set_terminal_size(session.writer.as_fd(), &window).map_err(BridgeError::internal)?;
    drop(sessions);
    Ok(json!(true))
}

fn handle_terminal_close(state: &BridgeState, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        id: String,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    let mut sessions = state
        .terminals
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(session) = sessions.remove(&params.id) {
        session.closed.store(true, Ordering::Release);
        drop(sessions);
        Ok(json!(true))
    } else {
        Err(BridgeError::not_found("terminal session not found"))
    }
}

fn spawn_task(
    state: &Arc<BridgeState>,
    container: String,
    operation: &'static str,
    work: impl FnOnce(&BridgeState, &str) -> std::result::Result<Option<String>, BridgeError>
    + Send
    + 'static,
) -> RpcResult {
    let lease = state.reserve_mutation(&container)?;
    let id = Uuid::new_v4().to_string();
    let record = TaskRecord {
        id: id.clone(),
        container,
        operation,
        status: "running",
        phase: "preparing",
        progress: None,
        output_path: None,
        error: None,
    };
    state.insert_task(record.clone())?;
    let task_state = Arc::clone(state);
    let task_id = id;
    thread::spawn(move || {
        let _lease = lease;
        let outcome = work(&task_state, &task_id);
        task_state.update_task(&task_id, |task| match outcome {
            Ok(output_path) => {
                task.output_path = output_path;
                task.status = "completed";
                task.phase = "completed";
                task.progress = Some(100);
            }
            Err(error) => {
                task.status = "failed";
                task.phase = "failed";
                task.error = Some(error.message);
            }
        });
    });
    serde_json::to_value(record).map_err(BridgeError::internal)
}

fn ensure_done(response: &Response) -> std::result::Result<(), BridgeError> {
    if matches!(response, Response::Done) {
        Ok(())
    } else {
        Err(BridgeError::internal("unexpected daemon task response"))
    }
}

fn handle_archive_install(state: &Arc<BridgeState>, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        name: String,
        archive_path: String,
        size_bytes: Option<u64>,
        #[serde(default)]
        force: bool,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    if params.size_bytes == Some(0) {
        return Err(BridgeError::bad("image size must be greater than zero"));
    }
    let archive = std::path::absolute(Path::new(&params.archive_path))
        .map_err(|e| BridgeError::bad(e.to_string()))?;
    let container = params.name.clone();
    spawn_task(state, container, "install", move |state, task_id| {
        let selected = ConfigEntry::prepare_install_in_home(
            &state.home,
            Some(&params.name),
            params.size_bytes.is_some(),
        )
        .map_err(BridgeError::internal)?;
        let config = selected.load_for_install().map_err(BridgeError::internal)?;
        state.update_task(task_id, |task| task.phase = "installing");
        let response = daemon_request(
            &state.client,
            Some(config),
            Operation::Install {
                archive,
                size: params.size_bytes,
                force: params.force,
            },
        )?;
        ensure_done(&response)?;
        Ok(None)
    })
}

fn default_archive_output(home: &Path, name: &str, suffix: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    home.join(".kurumidroid")
        .join("archives")
        .join(format!("{name}-{ts}.{suffix}"))
}

fn handle_archive_backup(state: &Arc<BridgeState>, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        name: String,
        format: Option<String>,
        output_path: Option<String>,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    let extension = params.format.unwrap_or_else(|| "zst".to_owned());
    if !matches!(extension.as_str(), "tar" | "xz" | "zst" | "zip") {
        return Err(BridgeError::bad("format must be tar, xz, zst, or zip"));
    }
    let output = match params.output_path.filter(|p| !p.trim().is_empty()) {
        Some(path) => {
            std::path::absolute(Path::new(&path)).map_err(|e| BridgeError::bad(e.to_string()))?
        }
        None => default_archive_output(&state.home, &params.name, &extension),
    };
    let container = params.name.clone();
    spawn_task(state, container, "backup", move |state, task_id| {
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).map_err(BridgeError::internal)?;
        }
        let selected = find_entry(state, &params.name)?;
        let config = selected.load_config().map_err(BridgeError::internal)?;
        state.update_task(task_id, |task| task.phase = "archiving");
        let response = daemon_request(
            &state.client,
            Some(config),
            Operation::Backup {
                output: output.clone(),
            },
        )?;
        ensure_done(&response)?;
        Ok(Some(output.to_string_lossy().into_owned()))
    })
}

fn handle_archive_export(state: &Arc<BridgeState>, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        name: String,
        output_path: Option<String>,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    let output = match params.output_path.filter(|p| !p.trim().is_empty()) {
        Some(path) => {
            std::path::absolute(Path::new(&path)).map_err(|e| BridgeError::bad(e.to_string()))?
        }
        None => default_archive_output(&state.home, &params.name, "kurumidroid"),
    };
    let container = params.name.clone();
    spawn_task(state, container, "export", move |state, task_id| {
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).map_err(BridgeError::internal)?;
        }
        let selected = find_entry(state, &params.name)?;
        let config = selected.load_for_export().map_err(BridgeError::internal)?;
        state.update_task(task_id, |task| task.phase = "archiving");
        let response = daemon_request(
            &state.client,
            Some(config),
            Operation::Export {
                output: output.clone(),
            },
        )?;
        ensure_done(&response)?;
        Ok(Some(output.to_string_lossy().into_owned()))
    })
}

fn handle_archive_inspect(params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        package_path: String,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    let package =
        ContainerPackage::open(Path::new(&params.package_path)).map_err(BridgeError::internal)?;
    let manifest = package.manifest();
    let paths: Vec<String> = manifest
        .config
        .external_paths()
        .into_iter()
        .map(|item| item.key)
        .collect();
    Ok(json!({
        "name": manifest.config.container.name,
        "version": manifest.version,
        "rootfs_sha256": manifest.rootfs_sha256,
        "external_paths": paths,
    }))
}

fn handle_archive_import(state: &Arc<BridgeState>, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        package_path: String,
        name: Option<String>,
        size_bytes: Option<u64>,
        #[serde(default)]
        mappings: BTreeMap<String, String>,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    if params.size_bytes == Some(0) {
        return Err(BridgeError::bad("image size must be greater than zero"));
    }
    let size_bytes = params.size_bytes;
    let path = PathBuf::from(&params.package_path);
    let container_name = match params.name.filter(|value| !value.trim().is_empty()) {
        Some(name) => name,
        None => ContainerPackage::open(&path)
            .map_err(BridgeError::internal)?
            .manifest()
            .config
            .container
            .name
            .clone(),
    };
    let mappings: Vec<(String, PathBuf)> = params
        .mappings
        .into_iter()
        .map(|(key, value)| {
            let mapped = PathBuf::from(value);
            if !mapped.is_absolute() {
                return Err(BridgeError::bad(format!(
                    "mapping for {key} must be an absolute host path"
                )));
            }
            Ok((key, mapped))
        })
        .collect::<std::result::Result<_, _>>()?;
    let target_name = container_name.clone();
    spawn_task(state, container_name, "import", move |state, task_id| {
        let mut package = ContainerPackage::open(&path).map_err(BridgeError::internal)?;
        let pending = PendingImport::prepare_in_home(
            &state.home,
            package.manifest().config.clone(),
            Some(&target_name),
            &mappings,
            size_bytes.is_some(),
        )
        .map_err(BridgeError::internal)?;
        state.update_task(task_id, |task| task.phase = "verifying");
        let payload = package
            .verified_rootfs(pending.directory())
            .map_err(BridgeError::internal)?;
        state.update_task(task_id, |task| task.phase = "installing");
        let response = daemon_request(
            &state.client,
            Some(pending.config().clone()),
            Operation::Install {
                archive: payload.path().to_path_buf(),
                size: size_bytes,
                force: false,
            },
        )?;
        ensure_done(&response)?;
        payload.close().map_err(BridgeError::internal)?;
        pending.commit().map_err(BridgeError::internal)?;
        Ok(None)
    })
}

fn handle_tasks_list(state: &BridgeState) -> RpcResult {
    let guard = state
        .tasks
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let list: Vec<TaskRecord> = guard.iter().rev().cloned().collect();
    drop(guard);
    serde_json::to_value(list).map_err(BridgeError::internal)
}

fn handle_tasks_detail(state: &BridgeState, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        id: String,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    let guard = state
        .tasks
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let task = guard
        .iter()
        .find(|item| item.id == params.id)
        .cloned()
        .ok_or_else(|| BridgeError::not_found("task not found"))?;
    drop(guard);
    serde_json::to_value(task).map_err(BridgeError::internal)
}

fn handle_logs_read(state: &BridgeState, params: Value) -> RpcResult {
    #[derive(Deserialize)]
    struct Params {
        source: String,
        container: Option<String>,
        tail: Option<usize>,
    }
    let params: Params =
        serde_json::from_value(params).map_err(|e| BridgeError::bad(e.to_string()))?;
    let tail = params.tail.unwrap_or(200).min(1000);
    let path = match (params.source.as_str(), params.container.as_deref()) {
        ("daemon", _) => format!("/api/v1/logs/daemon?tail={tail}"),
        ("boot", Some(name)) if !name.is_empty() => {
            validate_container_name(name)?;
            format!("/api/v1/containers/{name}/logs?tail={tail}")
        }
        ("boot", _) => format!("/api/v1/logs/boot?tail={tail}"),
        other => return Err(BridgeError::bad(format!("invalid log source: {other:?}"))),
    };

    let Ok(listen) = ConfigEntry::load_listen_at(&state.registry_path) else {
        return Ok(json!({ "available": false, "lines": [] }));
    };
    let token = match listen.token {
        Some(token) if !token.is_empty() => token,
        _ => {
            let raw = if current_endpoint(&state.client) != TRANSPORT_ENDPOINT {
                std::fs::read_to_string(LEGACY_API_TOKEN_PATH).ok()
            } else {
                kurumidroid_host::logs::api_token_path()
                    .ok()
                    .and_then(|token_path| std::fs::read_to_string(token_path).ok())
            };
            let Some(raw) = raw else {
                return Ok(json!({ "available": false, "lines": [] }));
            };
            raw.trim_end_matches(['\r', '\n']).to_owned()
        }
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], listen.port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_secs(2)) else {
        return Ok(json!({ "available": false, "lines": [] }));
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n",
        listen.port
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return Ok(json!({ "available": false, "lines": [] }));
    }
    let mut raw = Vec::new();
    if stream.take(4 * 1024 * 1024).read_to_end(&mut raw).is_err() {
        return Ok(json!({ "available": false, "lines": [] }));
    }
    let Some(body) = extract_http_body(&raw) else {
        return Ok(json!({ "available": false, "lines": [] }));
    };
    let Ok(parsed) = serde_json::from_slice::<Value>(&body) else {
        return Ok(json!({ "available": false, "lines": [] }));
    };
    let lines = parsed
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(json!({ "available": true, "lines": lines }))
}

fn extract_http_body(raw: &[u8]) -> Option<Vec<u8>> {
    let split = raw.windows(4).position(|window| window == b"\r\n\r\n")?;
    let header_text = std::str::from_utf8(&raw[..split]).ok()?;
    let status_line = header_text.lines().next()?;
    let status_code: u16 = status_line.split_whitespace().nth(1)?.parse().ok()?;
    if !(200..300).contains(&status_code) {
        return None;
    }
    let body = &raw[split + 4..];
    let chunked = header_text.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("transfer-encoding:") && lower.contains("chunked")
    });
    if !chunked {
        return Some(body.to_vec());
    }
    let mut decoded = Vec::new();
    let mut cursor = body;
    loop {
        let crlf = cursor.windows(2).position(|window| window == b"\r\n")?;
        let size_line = std::str::from_utf8(&cursor[..crlf]).ok()?;
        let size_hex = size_line.split(';').next()?.trim();
        let size = usize::from_str_radix(size_hex, 16).ok()?;
        cursor = &cursor[crlf + 2..];
        if size == 0 {
            break;
        }
        if cursor.len() < size + 2 {
            return None;
        }
        decoded.extend_from_slice(&cursor[..size]);
        cursor = &cursor[size + 2..];
    }
    Some(decoded)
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

fn base64_decode(input: &str) -> std::result::Result<Vec<u8>, String> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(4) {
        return Err("invalid base64 length".to_owned());
    }
    let decode_val = |byte: u8| -> std::result::Result<u8, String> {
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
        let a = u32::from(decode_val(chunk[0])?);
        let b = u32::from(decode_val(chunk[1])?);
        let c = if chunk[2] == b'=' {
            0
        } else {
            u32::from(decode_val(chunk[2])?)
        };
        let d = if chunk[3] == b'=' {
            0
        } else {
            u32::from(decode_val(chunk[3])?)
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
#[path = "../tests/unit/bridge/tests.rs"]
mod tests;
