use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::{Path, State},
    response::Response,
};
use kurumi_containerd_config::ConfigEntry;
use kurumi_containerd_daemon::{Client, Operation, Response as Reply};
use kurumi_containerd_host::cgroup::ResourceUsage;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::{
    App, Error, Result,
    containers::{self, Running},
    data, events, internal,
};

const INTERVAL: Duration = Duration::from_secs(1);

#[cfg(test)]
#[path = "../tests/unit/monitor.rs"]
mod tests;

#[derive(Default)]
pub struct Monitor(Mutex<Option<Arc<Snapshot>>>);

struct Snapshot {
    sampled: Instant,
    running: BTreeMap<String, Running>,
    metrics: BTreeMap<String, Value>,
    counters: BTreeMap<String, (u64, Instant)>,
}

impl Snapshot {
    fn collect(client: &Client, previous: Option<&Self>) -> Result<Self> {
        let entries = ConfigEntry::list_home().map_err(internal)?;
        let running = containers::running(client)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(internal)?
            .as_secs();
        let mut metrics = BTreeMap::new();
        let mut counters = BTreeMap::new();
        for entry in entries {
            let name = &entry.name;
            let active = running.get(name);
            let usage = active
                .and_then(|_| {
                    let config = entry.load_config().ok()?;
                    match containers::request(client, Some(config), Operation::Stats) {
                        Ok(Reply::Stats(usage)) => Some(usage),
                        _ => None,
                    }
                })
                .unwrap_or_default();
            let sampled = Instant::now();
            let baseline = previous
                .filter(|snapshot| snapshot.running.get(name) == active)
                .and_then(|snapshot| snapshot.counters.get(name))
                .copied();
            let cpu = usage.cpu_usec.and_then(|current| {
                counters.insert(name.clone(), (current, sampled));
                let (before, time) = baseline?;
                let elapsed = sampled.duration_since(time).as_secs_f64();
                let used = Duration::from_micros(current.checked_sub(before)?);
                usage_percent(used.as_secs_f64(), elapsed)
            });
            metrics.insert(
                name.clone(),
                metric(
                    name,
                    &usage,
                    cpu,
                    active.map(|state| now.saturating_sub(state.started_at_unix)),
                ),
            );
        }
        Ok(Self {
            sampled: Instant::now(),
            running,
            metrics,
            counters,
        })
    }

    fn select(&self, name: Option<&str>) -> Result<Value> {
        match name {
            Some(name) => self.metrics.get(name).cloned().ok_or(Error::MISSING),
            None => Ok(json!(self.metrics.values().collect::<Vec<_>>())),
        }
    }
}

fn usage_percent(used: f64, total: f64) -> Option<f64> {
    if total > 0.0 {
        Some(100.0 * used / total)
    } else {
        None
    }
}

fn metric(name: &str, usage: &ResourceUsage, cpu: Option<f64>, uptime: Option<u64>) -> Value {
    let percent = usage
        .memory_bytes
        .zip(usage.memory_limit)
        .and_then(|(used, limit)| {
            #[allow(clippy::cast_precision_loss)]
            usage_percent(used as f64, limit as f64)
        });
    json!({
        "name":name, "active":uptime.is_some(), "uptime_seconds":uptime,
        "cpu":{"usage_percent":cpu,"usage_usec":usage.cpu_usec,"quota_usec":usage.quota_usec,"period_usec":usage.period_usec},
        "memory":{"usage_bytes":usage.memory_bytes,"limit_bytes":usage.memory_limit,"usage_percent":percent},
        "swap":{"usage_bytes":usage.swap_bytes,"limit_bytes":usage.swap_limit},
        "pids":{"current":usage.pids,"limit":usage.pids_limit},
        "io":{"read_bytes":usage.read_bytes,"write_bytes":usage.write_bytes}
    })
}

async fn snapshot(app: &App) -> Result<Arc<Snapshot>> {
    let mut cache = app.monitor.0.lock().await;
    if let Some(current) = cache
        .as_ref()
        .filter(|snapshot| snapshot.sampled.elapsed() < INTERVAL)
    {
        return Ok(current.clone());
    }
    let previous = cache.clone();
    let next = Arc::new(
        app.blocking(move |client| Snapshot::collect(&client, previous.as_deref()))
            .await?,
    );
    *cache = Some(next.clone());
    Ok(next)
}

type Params = Path<BTreeMap<String, String>>;

pub async fn stats(State(app): State<App>, Path(params): Params) -> Result<Json<Value>> {
    let name = params.get("name").map(String::as_str);
    if let Some(name) = name {
        containers::validate(name)?;
    }
    Ok(data(snapshot(&app).await?.select(name)?))
}

pub async fn stream(State(app): State<App>, params: Params) -> Result<Response> {
    let Json(first) = stats(State(app.clone()), Path(params.clone())).await?;
    let source = app.clone();
    Ok(events::subscribe(&app, |sender| async move {
        sender.send("stats", &first["data"], None).await?;
        loop {
            tokio::time::sleep(INTERVAL).await;
            let next = snapshot(&source).await?;
            sender
                .send(
                    "stats",
                    next.select(params.get("name").map(String::as_str))?,
                    None,
                )
                .await?;
        }
    }))
}

pub async fn events(State(app): State<App>) -> Result<Response> {
    let mut last = snapshot(&app).await?;
    let source = app.clone();
    Ok(events::subscribe(&app, |sender| async move {
        sender.send("snapshot", &last.running, None).await?;
        loop {
            tokio::time::sleep(INTERVAL).await;
            let current = snapshot(&source).await?;
            for name in last
                .running
                .keys()
                .filter(|name| !current.running.contains_key(*name))
            {
                sender
                    .send("container.stopped", json!({"name":name}), None)
                    .await?;
            }
            for (name, state) in &current.running {
                let kind = match last.running.get(name) {
                    Some(before) if before == state => continue,
                    Some(_) => "container.restarted",
                    None => "container.started",
                };
                sender
                    .send(kind, json!({"name":name, "state":state}), None)
                    .await?;
            }
            last = current;
        }
    }))
}
