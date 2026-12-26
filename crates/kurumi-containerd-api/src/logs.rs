// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{collections::VecDeque, io};

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::Response,
    routing::get,
};
use kurumi_containerd_daemon::LogReceivers;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;
use uuid::Uuid;

use crate::{App, Error, Result, containers, data, events};

const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_LINES: usize = 16_384;
const MAX_TAIL: usize = 1000;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/{source}", get(history))
        .route("/{source}/stream", get(stream))
        .route("/{name}/{source}", get(history))
        .route("/{name}/{source}/stream", get(stream))
}

#[derive(Default)]
pub struct Logs {
    daemon: watch::Sender<History>,
    boot: watch::Sender<History>,
}

impl Logs {
    pub fn listen(&self, channels: LogReceivers) -> io::Result<()> {
        for (socket, sender, label) in [
            (channels.client, &self.daemon, "[client] "),
            (channels.daemon, &self.daemon, ""),
            (channels.container, &self.boot, ""),
        ] {
            let sender = sender.clone();
            socket.set_nonblocking(true)?;
            let socket = tokio::net::UnixDatagram::from_std(socket)?;
            tokio::spawn(async move {
                let mut buffer = vec![0; 64 * 1024];
                while let Ok(size) = socket.recv(&mut buffer).await {
                    let text = String::from_utf8_lossy(&buffer[..size]);
                    sender.send_modify(|history| history.append(&text, label));
                }
            });
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct Selection {
    source: Option<String>,
    name: Option<String>,
}

impl Selection {
    async fn subscribe(&self, app: &App) -> Result<watch::Receiver<History>> {
        let sender = match (self.source.as_deref(), &self.name) {
            (Some("daemon"), None) => &app.logs.daemon,
            (Some("boot"), None) => &app.logs.boot,
            (None | Some("boot"), Some(name)) => {
                containers::validate(name)?;
                // A daemon can also host containers started from a different HOME.
                let prefix = self.prefix();
                if self.source.is_none()
                    || !app
                        .logs
                        .boot
                        .borrow()
                        .lines
                        .iter()
                        .any(|line| line.starts_with(&prefix))
                {
                    let name = name.clone();
                    app.blocking(move |_| containers::entry(&name).map(|_| ()))
                        .await?;
                }
                &app.logs.boot
            }
            _ => return Err(Error::MISSING),
        };
        Ok(sender.subscribe())
    }

    fn prefix(&self) -> String {
        self.name
            .as_ref()
            .map_or_else(String::new, |name| format!("[{name}] "))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    tail: Option<usize>,
}

impl Options {
    fn tail(self, default: usize) -> Result<usize> {
        match self.tail {
            None => Ok(default),
            Some(tail) if tail <= MAX_TAIL => Ok(tail),
            Some(_) => Err(Error::BAD),
        }
    }
}

#[derive(Clone, Copy)]
struct Cursor {
    generation: u64,
    sequence: u64,
}

impl Cursor {
    fn parse(value: &str) -> Result<Self> {
        let (generation, sequence) = value.split_once(':').ok_or(Error::BAD)?;
        Ok(Self {
            generation: generation.parse().map_err(|_| Error::BAD)?,
            sequence: sequence.parse().map_err(|_| Error::BAD)?,
        })
    }
}

#[derive(Serialize)]
struct Line {
    id: String,
    message: String,
}

struct History {
    generation: u64,
    sequence: u64,
    bytes: usize,
    lines: VecDeque<Box<str>>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            generation: Uuid::new_v4().as_u64_pair().0,
            sequence: 0,
            bytes: 0,
            lines: VecDeque::new(),
        }
    }
}

struct Batch {
    lines: VecDeque<Line>,
    cursor: Cursor,
    reset: bool,
    more: bool,
}

impl History {
    fn append(&mut self, text: &str, label: &str) {
        for message in text.lines() {
            self.sequence += 1;
            let record: Box<str> = if label.is_empty() {
                message.into()
            } else {
                format!("{label}{message}").into_boxed_str()
            };
            self.bytes += record.len();
            self.lines.push_back(record);
            while self.bytes > MAX_BYTES || self.lines.len() > MAX_LINES {
                self.bytes -= self.lines.pop_front().unwrap().len();
            }
        }
    }

    fn read(&self, prefix: &str, tail: usize, cursor: Option<Cursor>) -> Batch {
        let base = self.sequence - self.lines.len() as u64;
        let resume = cursor.filter(|pos| {
            pos.generation == self.generation && (base..=self.sequence).contains(&pos.sequence)
        });
        let mut batch = Batch {
            lines: VecDeque::new(),
            cursor: Cursor {
                generation: self.generation,
                sequence: self.sequence,
            },
            reset: cursor.is_some() && resume.is_none(),
            more: false,
        };
        let line = |index: usize, message: &str| Line {
            id: format!("{}:{}", self.generation, base + index as u64 + 1),
            message: message.to_owned(),
        };
        if let Some(pos) = resume {
            let start = usize::try_from(pos.sequence - base).unwrap();
            let mut bytes = 0;
            for (index, message) in self.lines.iter().enumerate().skip(start) {
                if let Some(message) = message.strip_prefix(prefix) {
                    bytes += message.len();
                    batch.lines.push_back(line(index, message));
                    if bytes >= 256 * 1024 || batch.lines.len() == MAX_TAIL {
                        batch.cursor.sequence = base + index as u64 + 1;
                        batch.more = batch.cursor.sequence < self.sequence;
                        break;
                    }
                }
            }
        } else {
            for (index, message) in self.lines.iter().enumerate().rev() {
                if batch.lines.len() == tail {
                    break;
                }
                if let Some(message) = message.strip_prefix(prefix) {
                    batch.lines.push_front(line(index, message));
                }
            }
        }
        batch
    }
}

pub async fn history(
    State(app): State<App>,
    Path(selection): Path<Selection>,
    Query(options): Query<Options>,
) -> Result<Json<Value>> {
    let tail = options.tail(if selection.source.as_deref() == Some("boot") {
        MAX_LINES
    } else {
        200
    })?;
    let receiver = selection.subscribe(&app).await?;
    let batch = receiver.borrow().read(&selection.prefix(), tail, None);
    Ok(data(batch.lines))
}

pub async fn stream(
    State(app): State<App>,
    Path(selection): Path<Selection>,
    Query(options): Query<Options>,
    headers: HeaderMap,
) -> Result<Response> {
    let cursor = headers
        .get("last-event-id")
        .map(|header| Cursor::parse(header.to_str().map_err(|_| Error::BAD)?))
        .transpose()?;
    let tail = options.tail(100)?;
    let mut receiver = selection.subscribe(&app).await?;
    let prefix = selection.prefix();
    let name = selection.name.or(selection.source).ok_or(Error::BAD)?;
    let mut batch = receiver.borrow_and_update().read(&prefix, tail, cursor);
    Ok(events::subscribe(&app, |sender| async move {
        loop {
            if batch.reset {
                sender.send("reset", json!({"name":name}), None).await?;
            }
            for line in batch.lines {
                sender
                    .send(
                        "log",
                        json!({"name":name,"message":line.message}),
                        Some(line.id),
                    )
                    .await?;
            }
            if !batch.more && receiver.changed().await.is_err() {
                return Ok(());
            }
            batch = receiver
                .borrow_and_update()
                .read(&prefix, tail, Some(batch.cursor));
        }
    }))
}

#[cfg(test)]
#[path = "../tests/unit/logs.rs"]
mod tests;
