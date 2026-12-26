// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::collections::BTreeMap;

use eventsource_stream::{Event, Eventsource as _};
use futures_util::{Stream, StreamExt as _};
use gloo_timers::future::TimeoutFuture;
use js_sys::Uint8Array;
use serde::Deserialize;
use tessera_ui::State;
use wasm_streams::ReadableStream;
use web_sys::Response;

use super::client::{Client, Code, Error, Result};
use crate::state::{Change, Line, Logs, Metrics, Running, Statistics, Store, Task};

#[derive(Deserialize)]
struct Message {
    message: String,
}

pub enum Feed {
    Events,
    Stats(State<Statistics>),
    Detail(State<Statistics>),
    Identity(String),
    Logs(State<Logs>),
    Task(State<Option<Task>>),
}

pub(super) fn events(response: Response) -> Result<impl Stream<Item = Result<Event>> + Unpin> {
    let body = response.body().ok_or(Error("invalid"))?;
    Ok(ReadableStream::from_raw(body)
        .into_stream()
        .map(|chunk| chunk.map(|value| Uint8Array::new(&value).to_vec()))
        .eventsource()
        .map(|event| event.map_err(|_| Error("network"))))
}

impl Feed {
    async fn apply(&self, client: &Client, store: State<Store>, event: Event) -> Result<bool> {
        let data = &event.data;
        match (self, event.event.as_str()) {
            (_, "error") => return Err(serde_json::from_str::<Code>(data)?.error()),
            (Self::Events, "snapshot") => {
                let running = serde_json::from_str(data)?;
                store.with_mut(|s| s.snapshot(running));
            }
            (Self::Events, "container.started" | "container.stopped" | "container.restarted") => {
                let change = serde_json::from_str(data)?;
                store.with_mut(|s| s.change(change));
            }
            (Self::Identity(name), kind) => {
                let state = match kind {
                    "snapshot" => {
                        serde_json::from_str::<BTreeMap<String, Running>>(data)?.remove(name)
                    }
                    "container.started" | "container.restarted" | "container.stopped" => {
                        let change: Change = serde_json::from_str(data)?;
                        if change.name != *name {
                            return Ok(false);
                        }
                        change.state
                    }
                    _ => return Ok(false),
                };
                let changed = store.with(|s| {
                    s.detail.as_ref().is_some_and(|item| {
                        item.pid != state.as_ref().map(|r| r.pid)
                            || item.generation != state.as_ref().map(|r| r.generation)
                    })
                });
                if changed {
                    let detail = client.get(&format!("containers/{name}")).await?;
                    store.with_mut(|s| s.detail = Some(detail));
                }
            }
            (Self::Stats(stats) | Self::Detail(stats), "stats") => {
                let items = if matches!(self, Self::Detail(_)) {
                    vec![serde_json::from_str::<Metrics>(data)?]
                } else {
                    serde_json::from_str(data)?
                };
                let sample = stats.with(|s| s.sample(items));
                stats.set_if_changed(sample);
            }
            (Self::Task(current), "task.updated" | "task.completed" | "task.failed") => {
                let task: Task = serde_json::from_str(data)?;
                let finished = task.status != "running";
                current.set_if_changed(Some(task));
                return Ok(finished);
            }
            _ => {}
        }
        Ok(false)
    }
}

fn append_logs(logs: &mut Logs, batch: Vec<Result<Event>>) -> Result<()> {
    for event in batch {
        let event = event?;
        match event.event.as_str() {
            "reset" => logs.lines.clear(),
            "log" => {
                let Message { message } = serde_json::from_str(&event.data)?;
                logs.append(Line {
                    id: event.id.into(),
                    message,
                });
            }
            "error" => return Err(serde_json::from_str::<Code>(&event.data)?.error()),
            _ => (),
        }
    }
    Ok(())
}

pub async fn watch(client: &Client, store: State<Store>, feed: Feed, path: &str) -> Result<()> {
    let mut delay = 1000;
    let mut retrying = false;
    loop {
        let result = async {
            let cursor = match feed {
                Feed::Logs(logs) => logs.with(|s| s.lines.back().map(|line| line.id.clone())),
                _ => None,
            };
            let (_request, response) = client.request("GET", path, cursor.as_deref()).await?;
            let mut stream = events(response)?;
            if retrying {
                store.with_mut(|s| s.reconnecting -= 1);
                retrying = false;
            }
            if let Feed::Logs(logs) = feed {
                // Publish buffered bursts together, without waiting for a batch to fill.
                let mut batches = stream.ready_chunks(64);
                while let Some(batch) = batches.next().await {
                    logs.with_mut(|s| append_logs(s, batch))?;
                    delay = 1000;
                }
            } else {
                while let Some(event) = stream.next().await {
                    if feed.apply(client, store, event?).await? {
                        return Ok(());
                    }
                    delay = 1000;
                }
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
