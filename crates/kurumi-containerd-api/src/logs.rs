use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    time::Duration,
};

use axum::{
    Json,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::Response,
};
use kurumi_containerd_host::logs::LogFile;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{App, Error, Result, containers, data, events, internal};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    tail: Option<usize>,
}

#[derive(Clone, Copy)]
struct Cursor {
    inode: u64,
    offset: u64,
}

impl Cursor {
    fn parse(value: &str) -> Result<Self> {
        let (inode, offset) = value.split_once(':').ok_or(Error::BAD)?;
        Ok(Self {
            inode: inode.parse().map_err(|_| Error::BAD)?,
            offset: offset.parse().map_err(|_| Error::BAD)?,
        })
    }
}

#[derive(Serialize)]
struct Line {
    id: String,
    message: String,
}

#[derive(Default)]
struct Batch {
    lines: VecDeque<Line>,
    cursor: Option<Cursor>,
    reset: bool,
    more: bool,
}

fn read(mut file: File, name: &str, tail: usize, cursor: Option<Cursor>) -> std::io::Result<Batch> {
    let meta = file.metadata()?;
    let inode = meta.ino();
    let end = meta.len();
    let mut resume = cursor.filter(|pos| pos.inode == inode && pos.offset <= end);
    if let Some(pos) = resume.filter(|pos| pos.offset != 0) {
        file.seek(SeekFrom::Start(pos.offset - 1))?;
        let mut byte = [0];
        if file.read(&mut byte)? != 1 || byte != *b"\n" {
            resume = None;
        }
    }
    let mut batch = Batch {
        reset: cursor.is_some() && resume.is_none(),
        ..Batch::default()
    };
    let start = resume.map_or_else(|| end.saturating_sub(4 * 1024 * 1024), |pos| pos.offset);
    file.seek(SeekFrom::Start(start))?;
    let mut buffer = Vec::new();
    let limit = if resume.is_some() {
        (end - start).min(256 * 1024)
    } else {
        end - start
    };
    file.take(limit).read_to_end(&mut buffer)?;
    let prefix = format!("[{name}] ");
    let mut offset = start;
    for line in buffer.split_inclusive(|byte| *byte == b'\n') {
        if !line.ends_with(b"\n") {
            break;
        }
        let partial = offset == start && start != 0 && resume.is_none();
        offset += line.len() as u64;
        if !partial && let Some(content) = line.strip_prefix(prefix.as_bytes()) {
            let message = String::from_utf8_lossy(content)
                .trim_end_matches(['\r', '\n'])
                .to_owned();
            batch.lines.push_back(Line {
                id: format!("{inode}:{offset}"),
                message,
            });
            if resume.is_none() && batch.lines.len() > tail {
                batch.lines.pop_front();
            }
        }
    }
    batch.more = start + limit < end && offset > start;
    batch.cursor = Some(Cursor { inode, offset });
    Ok(batch)
}

async fn load(
    app: &App,
    name: String,
    tail: usize,
    cursor: Option<Cursor>,
    initial: bool,
) -> Result<Batch> {
    if tail > 1000 {
        return Err(Error::BAD);
    }
    app.blocking(move |_| {
        if initial {
            containers::entry(&name)?;
        }
        match LogFile::read_console().map_err(internal)? {
            Some(file) => read(file, &name, tail, cursor).map_err(internal),
            None => Ok(Batch {
                reset: cursor.is_some(),
                ..Batch::default()
            }),
        }
    })
    .await
}

pub async fn history(
    State(app): State<App>,
    Path(name): Path<String>,
    Query(options): Query<Options>,
) -> Result<Json<Value>> {
    let batch = load(&app, name, options.tail.unwrap_or(200), None, true).await?;
    Ok(data(batch.lines))
}

pub async fn stream(
    State(app): State<App>,
    Path(name): Path<String>,
    Query(options): Query<Options>,
    headers: HeaderMap,
) -> Result<Response> {
    let cursor = headers
        .get("last-event-id")
        .map(|header| Cursor::parse(header.to_str().map_err(|_| Error::BAD)?))
        .transpose()?;
    let tail = options.tail.unwrap_or(100);
    let mut batch = load(&app, name.clone(), tail, cursor, true).await?;
    let source = app.clone();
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
            if !batch.more {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            batch = load(&source, name.clone(), tail, batch.cursor, false).await?;
        }
    }))
}

#[cfg(test)]
#[path = "../tests/unit/logs.rs"]
mod tests;
