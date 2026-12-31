// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    collections::HashMap,
    fs::Permissions,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use arc_swap::ArcSwap;
use axum::{
    Json,
    body::Body,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt as _;
use serde_json::{Value, json};
use tempfile::{Builder, TempDir};
use tokio::{
    fs::File,
    io::AsyncWriteExt as _,
    sync::{OwnedSemaphorePermit, Semaphore},
};
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use crate::{App, Error, Result, data, internal, try_rcu};

const MAX_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const EXPIRES: Duration = Duration::from_secs(3600);
const TOO_LARGE: Error = Error(
    StatusCode::PAYLOAD_TOO_LARGE,
    "FILE_TOO_LARGE",
    "Archive exceeds 8 GiB",
);

pub struct Artifact {
    pub path: PathBuf,
    _directory: TempDir,
    _permit: OwnedSemaphorePermit,
}

pub struct Storage {
    home: PathBuf,
    slots: Arc<Semaphore>,
    files: ArcSwap<HashMap<Uuid, (Instant, Arc<Artifact>)>>,
}

impl Storage {
    pub fn new(home: PathBuf) -> Self {
        Self {
            home,
            slots: Arc::new(Semaphore::new(8)),
            files: ArcSwap::default(),
        }
    }

    pub fn reserve(&self, extension: &str) -> Result<Artifact> {
        let permit = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| Error::BUSY)?;
        let directory = Builder::new()
            .prefix(".kurumidroid-api-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(&self.home)
            .map_err(internal)?;
        Ok(Artifact {
            path: directory.path().join(format!("archive.{extension}")),
            _directory: directory,
            _permit: permit,
        })
    }

    pub fn publish(&self, artifact: Artifact, size: u64) -> Result<Uuid> {
        if size == 0 {
            return Err(Error::BAD);
        }
        if size > MAX_BYTES {
            return Err(TOO_LARGE);
        }
        let id = Uuid::new_v4();
        let created = Instant::now();
        let artifact = Arc::new(artifact);
        self.files.rcu(|current| {
            let mut files = current.as_ref().clone();
            files.insert(id, (created, Arc::clone(&artifact)));
            files
        });
        Ok(id)
    }

    pub fn get(&self, id: Uuid) -> Result<Arc<Artifact>> {
        self.files
            .load()
            .get(&id)
            .filter(|(time, _)| time.elapsed() < EXPIRES)
            .map(|(_, file)| file.clone())
            .ok_or(Error::MISSING)
    }

    fn expire(&self) {
        let now = Instant::now();
        let expired = |created: Instant| now.duration_since(created) >= EXPIRES;
        if !self.files.load().values().any(|(time, _)| expired(*time)) {
            return;
        }
        self.files.rcu(|current| {
            let mut files = current.as_ref().clone();
            files.retain(|_, (time, _)| !expired(*time));
            files
        });
    }

    fn remove(&self, id: Uuid) -> Result<()> {
        try_rcu(&self.files, |files| {
            files.remove(&id).ok_or(Error::MISSING)?;
            Ok(())
        })
    }
}

pub fn cleanup(app: App) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let source = app.clone();
            let _ = app
                .blocking(move |_| {
                    source.files.expire();
                    Ok(())
                })
                .await;
        }
    });
}

pub async fn upload(State(app): State<App>, body: Body) -> Result<(StatusCode, Json<Value>)> {
    let source = app.clone();
    let artifact = app
        .blocking(move |_| source.files.reserve("upload"))
        .await?;
    let mut output = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&artifact.path)
        .await
        .map_err(internal)?;
    let mut size = 0;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|_| Error::BAD)?;
        size += bytes.len() as u64;
        if size > MAX_BYTES {
            return Err(TOO_LARGE);
        }
        output.write_all(&bytes).await.map_err(internal)?;
    }
    output.flush().await.map_err(internal)?;
    let id = app.files.publish(artifact, size)?;
    Ok((
        StatusCode::CREATED,
        data(json!({"file_id":id,"size_bytes":size})),
    ))
}

pub async fn download(State(app): State<App>, Path(id): Path<Uuid>) -> Result<Response> {
    let artifact = app.files.get(id)?;
    let file = File::open(&artifact.path).await.map_err(internal)?;
    let length = file.metadata().await.map_err(internal)?.len();
    // Storage::reserve chooses this filename from the server's archive formats.
    let filename = artifact
        .path
        .file_name()
        .ok_or(Error::INTERNAL)?
        .to_string_lossy();
    let disposition = format!("attachment; filename=\"{filename}\"");
    let stream = ReaderStream::new(file).map(move |chunk| {
        let _keep_alive = &artifact;
        chunk
    });
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CONTENT_LENGTH, length.to_string()),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

pub async fn delete(State(app): State<App>, Path(id): Path<Uuid>) -> Result<StatusCode> {
    let source = app.clone();
    app.blocking(move |_| {
        source.files.remove(id)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}
