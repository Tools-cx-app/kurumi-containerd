// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    collections::{BTreeMap, VecDeque},
    rc::Rc,
};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub enum Page {
    #[default]
    Overview,
    Containers,
    Detail(String),
    Config(Option<String>),
    Services(String, ServiceManager),
    Logs(LogSource),
    Migration,
    Tasks,
    Task(String),
    System,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ServiceManager {
    Servicectl,
    OpenRc,
    Systemd,
}

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub enum LogSource {
    #[default]
    Daemon,
    Boot,
    Container(String),
}

impl LogSource {
    pub fn path(&self) -> String {
        match self {
            Self::Daemon => "logs/daemon".into(),
            Self::Boot => "logs/boot".into(),
            Self::Container(name) => format!("logs/{name}/boot"),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Start,
    Stop,
    Restart,
}

impl Action {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Container {
    pub name: String,
    pub active: bool,
    pub pid: Option<i32>,
    pub uuid: Option<String>,
    pub isolation: Option<String>,
    pub init_system: Option<String>,
    pub processes: Option<u64>,
    pub uptime_seconds: Option<u64>,
    pub generation: Option<u64>,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Usage {
    pub usage_bytes: Option<u64>,
    pub limit_bytes: Option<u64>,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Cpu {
    pub usage_percent: Option<f64>,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Io {
    pub read_bytes: Option<u64>,
    pub write_bytes: Option<u64>,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Pids {
    pub current: Option<u64>,
    pub limit: Option<u64>,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Metrics {
    pub name: String,
    pub active: bool,
    pub uptime_seconds: Option<u64>,
    pub cpu: Cpu,
    pub memory: Usage,
    pub swap: Usage,
    pub pids: Pids,
    pub io: Io,
}

#[derive(Clone, Deserialize)]
pub struct Report {
    pub host: String,
    pub required_namespaces_available: bool,
    pub capabilities: Vec<Capability>,
}

#[derive(Clone, Deserialize)]
pub struct Capability {
    pub name: String,
    pub available: bool,
    pub detail: String,
}

#[derive(Deserialize)]
pub struct Running {
    pub pid: i32,
    pub generation: u64,
}

#[derive(Deserialize)]
pub struct Change {
    pub name: String,
    pub state: Option<Running>,
}

pub struct Line {
    pub id: Rc<str>,
    pub message: String,
}

#[derive(Default)]
pub struct Logs {
    pub lines: VecDeque<Line>,
}

impl Logs {
    pub fn append(&mut self, line: Line) {
        if self.lines.back().is_some_and(|last| last.id == line.id) {
            return;
        }
        if self.lines.len() == 1000 {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Task {
    pub id: String,
    pub container: String,
    pub operation: String,
    pub status: String,
    pub phase: String,
    pub progress: Option<u8>,
    pub file_id: Option<String>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Store {
    pub version: String,
    pub available: bool,
    pub read_only: bool,
    pub reconnecting: usize,
    pub containers: Option<Vec<Container>>,
    pub detail: Option<Container>,
    pub editor: Option<crate::api::config::Editor>,
    pub services: Option<crate::api::services::Services>,
    pub report: Option<Rc<Report>>,
    pub tasks: Option<Rc<Vec<Task>>>,
    pub removed: Vec<String>,
    pub transferring: bool,
    pub busy: Vec<String>,
    pub notice: Option<&'static str>,
}

impl Store {
    pub fn open(&mut self) {
        self.notice = None;
        self.reconnecting = 0;
        self.report = None;
        self.detail = None;
        self.editor = None;
        self.services = None;
    }

    pub fn writable(&self, name: &str) -> bool {
        self.available
            && !self.read_only
            && !self.transferring
            && !self.busy.iter().any(|busy| busy == name)
    }

    pub fn snapshot(&mut self, running: BTreeMap<String, Running>) {
        for item in self.containers.iter_mut().flatten() {
            item.set_running(running.get(&item.name));
        }
    }

    pub fn change(&mut self, change: Change) {
        if let Some(item) = self
            .containers
            .iter_mut()
            .flatten()
            .find(|item| item.name == change.name)
        {
            item.set_running(change.state.as_ref());
        }
    }
}

#[derive(PartialEq)]
pub struct Statistics {
    items: Vec<Metrics>,
    pub cpu_history: History,
    pub memory_history: History,
}

pub type History = [Option<f64>; 40];

impl Default for Statistics {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            cpu_history: [None; 40],
            memory_history: [None; 40],
        }
    }
}

impl Statistics {
    pub fn get(&self, name: &str) -> Option<&Metrics> {
        let index = self
            .items
            .binary_search_by(|item| item.name.as_str().cmp(name))
            .ok()?;
        self.items.get(index)
    }

    pub fn sample(&self, mut items: Vec<Metrics>) -> Self {
        // Already ordered in current API snapshots. Index once for all visible rows.
        items.sort_unstable_by(|left, right| left.name.cmp(&right.name));
        let active = items.iter().filter(|item| item.active);
        // An incomplete sample must not look like a fall in aggregate usage.
        let cpu = active
            .clone()
            .map(|item| item.cpu.usage_percent)
            .reduce(sum)
            .flatten();
        let memory = active
            .map(|item| item.memory.usage_bytes.map(|v| v as f64))
            .reduce(sum)
            .flatten();
        let advance = |mut history: History, value| {
            history.rotate_left(1);
            history[history.len() - 1] = value;
            history
        };
        Self {
            items,
            cpu_history: advance(self.cpu_history, cpu),
            memory_history: advance(self.memory_history, memory),
        }
    }
}

pub fn matches_search(name: &str, query: &str) -> bool {
    query.is_empty()
        || name
            .as_bytes()
            .windows(query.len())
            .any(|part| part.eq_ignore_ascii_case(query.as_bytes()))
}

impl Container {
    pub fn service_manager(&self) -> ServiceManager {
        match (self.isolation.as_deref(), self.init_system.as_deref()) {
            (Some("shared-pid-ipc"), _) => ServiceManager::Servicectl,
            (_, Some("openrc" | "busybox")) => ServiceManager::OpenRc,
            (_, Some("systemd")) => ServiceManager::Systemd,
            _ => ServiceManager::Servicectl,
        }
    }

    fn set_running(&mut self, state: Option<&Running>) {
        self.active = state.is_some();
        self.pid = state.map(|state| state.pid);
        self.generation = state.map(|state| state.generation);
    }
}

fn sum(left: Option<f64>, right: Option<f64>) -> Option<f64> {
    Some(left? + right?)
}

pub fn bytes(value: Option<u64>) -> String {
    let Some(value) = value else {
        return "—".to_owned();
    };
    let mut number = value as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB"] {
        if number < 1024.0 || unit == "TiB" {
            return format!("{number:.1} {unit}");
        }
        number /= 1024.0;
    }
    unreachable!()
}

pub fn percent(value: Option<f64>) -> String {
    value.map_or_else(|| "—".to_owned(), |value| format!("{value:.1}%"))
}
