use std::collections::{BTreeMap, VecDeque};

use serde::Deserialize;

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub enum Page {
    #[default]
    Overview,
    Containers,
    Detail(String),
    Config(Option<String>),
    Services(String),
    Logs(LogSource),
    Migration,
    Tasks,
    Task(String),
    System,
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

#[derive(Deserialize)]
pub struct Line {
    pub id: String,
    pub message: String,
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
    pub stats: Vec<Metrics>,
    pub cpu_history: VecDeque<Option<f64>>,
    pub memory_history: VecDeque<Option<f64>>,
    pub logs: VecDeque<Line>,
    pub report: Option<Report>,
    pub tasks: Option<Vec<Task>>,
    pub task: Option<Task>,
    pub removed: Vec<String>,
    pub transferring: bool,
    pub busy: Vec<String>,
    pub notice: Option<&'static str>,
}

impl Store {
    pub fn open(&mut self) {
        self.notice = None;
        self.reconnecting = 0;
        self.logs.clear();
        self.report = None;
        self.task = None;
        self.detail = None;
        self.editor = None;
        self.services = None;
        self.stats.clear();
        self.cpu_history.clear();
        self.memory_history.clear();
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

    pub fn sample(&mut self, items: Vec<Metrics>) {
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
        self.cpu_history.push_back(cpu);
        self.memory_history.push_back(memory);
        if self.cpu_history.len() > 40 {
            self.cpu_history.pop_front();
            self.memory_history.pop_front();
        }
        self.stats = items;
    }

    pub fn append(&mut self, line: Line) {
        if self.logs.back().is_some_and(|last| last.id == line.id) {
            return;
        }
        self.logs.push_back(line);
        if self.logs.len() > 1000 {
            self.logs.pop_front();
        }
    }
}

impl Container {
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
