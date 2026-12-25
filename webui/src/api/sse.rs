use eventsource_stream::{Event, Eventsource as _};
use futures_util::StreamExt as _;
use gloo_timers::future::TimeoutFuture;
use js_sys::Uint8Array;
use serde::Deserialize;
use tessera_ui::State;
use wasm_streams::ReadableStream;

use super::client::{Client, Code, Error, Result};
use crate::state::{Change, Line, Metrics, Running, Store};

#[derive(Deserialize)]
struct Message {
    message: String,
}

pub enum Feed {
    Events,
    Stats,
    Detail,
    Identity(String),
    Logs,
    Task,
}

impl Feed {
    fn refresh_detail(&self, store: &Store, event: &Event) -> Result<bool> {
        let Self::Identity(name) = self else {
            return Ok(false);
        };
        match event.event.as_str() {
            "snapshot" => {
                let running: std::collections::BTreeMap<String, Running> =
                    serde_json::from_str(&event.data)?;
                let state = running.get(name);
                Ok(store.detail.as_ref().is_some_and(|item| {
                    item.pid != state.map(|r| r.pid)
                        || item.generation != state.map(|r| r.generation)
                }))
            }
            "container.started" | "container.restarted" | "container.stopped" => {
                Ok(serde_json::from_str::<Change>(&event.data)?.name == *name)
            }
            _ => Ok(false),
        }
    }

    fn apply(&self, store: &mut Store, event: Event, cursor: &mut Option<String>) -> Result<()> {
        let data = &event.data;
        match (self, event.event.as_str()) {
            (_, "error") => return Err(serde_json::from_str::<Code>(data)?.error()),
            (Self::Events, "snapshot") => store.snapshot(serde_json::from_str(data)?),
            (Self::Events, "container.started" | "container.stopped" | "container.restarted") => {
                store.change(serde_json::from_str(data)?);
            }
            (Self::Stats, "stats") => store.sample(serde_json::from_str(data)?),
            (Self::Detail, "stats") => {
                let metric: Metrics = serde_json::from_str(data)?;
                store.sample(vec![metric]);
            }
            (Self::Logs, "reset") => {
                store.logs.clear();
                *cursor = None;
            }
            (Self::Logs, "log") => {
                let Message { message } = serde_json::from_str(data)?;
                *cursor = Some(event.id.clone());
                store.append(Line {
                    id: event.id,
                    message,
                });
            }
            (Self::Task, "task.updated" | "task.completed" | "task.failed") => {
                store.task = Some(serde_json::from_str(data)?);
            }
            _ => {}
        }
        Ok(())
    }
}

pub async fn watch(client: &Client, store: State<Store>, feed: Feed, path: &str) -> Result<()> {
    let mut cursor = store.with(|s| s.logs.back().map(|line| line.id.clone()));
    let mut delay = 1000;
    let mut retrying = false;
    loop {
        let result = async {
            let (_request, response) = client.request("GET", path, cursor.as_deref()).await?;
            let body = response.body().ok_or(Error("invalid"))?;
            let mut events = ReadableStream::from_raw(body)
                .into_stream()
                .map(|chunk| chunk.map(|value| Uint8Array::new(&value).to_vec()))
                .eventsource();
            if retrying {
                store.with_mut(|s| s.reconnecting -= 1);
                retrying = false;
            }
            while let Some(event) = events.next().await {
                let event = event.map_err(|_| Error("network"))?;
                if let Feed::Identity(name) = &feed
                    && store.with(|s| feed.refresh_detail(s, &event))?
                {
                    let detail = client.get(&format!("containers/{name}")).await?;
                    store.with_mut(|s| s.detail = Some(detail));
                }
                store.with_mut(|s| feed.apply(s, event, &mut cursor))?;
                if matches!(feed, Feed::Task)
                    && store.with(|s| s.task.as_ref().is_some_and(|task| task.status != "running"))
                {
                    return Ok(());
                }
                delay = 1000;
            }
            Err::<(), _>(Error("network"))
        }
        .await;
        match result {
            Err(Error("network" | "timeout" | "busy" | "offline" | "failed")) => {
                if !retrying {
                    store.with_mut(|s| s.reconnecting += 1);
                    retrying = true;
                }
                TimeoutFuture::new(delay).await;
                delay = (delay * 2).min(30_000);
            }
            other => return other,
        }
    }
}
