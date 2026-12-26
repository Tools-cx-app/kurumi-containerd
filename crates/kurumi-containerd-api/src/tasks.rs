// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::collections::{BTreeMap, VecDeque};

use arc_swap::ArcSwap;
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::Response,
};
use kurumi_containerd_config::{ConfigEntry, PendingImport};
use kurumi_containerd_daemon::{Operation, Response as Reply};
use kurumi_containerd_host::package::ContainerPackage;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;
use uuid::Uuid;

use crate::{
    App, Error, Result,
    containers::{entry, request},
    data, events,
    files::Artifact,
    internal, try_rcu,
};

#[derive(Clone, Serialize)]
struct Task {
    id: Uuid,
    container: String,
    operation: &'static str,
    status: &'static str,
    phase: &'static str,
    progress: Option<u8>,
    file_id: Option<Uuid>,
    error: Option<&'static str>,
}

#[derive(Default)]
pub struct Tasks(ArcSwap<VecDeque<watch::Receiver<Task>>>);

impl Tasks {
    fn insert(&self, receiver: &watch::Receiver<Task>) -> Result<()> {
        try_rcu(&self.0, |tasks| {
            let running = tasks
                .iter()
                .rev()
                .filter(|task| task.borrow().status == "running")
                .take(2)
                .count();
            if running >= 2 {
                return Err(Error::BUSY);
            }
            if tasks.len() >= 128 {
                let index = tasks
                    .iter()
                    .position(|task| task.borrow().status != "running")
                    .ok_or(Error::BUSY)?;
                tasks.remove(index);
            }
            tasks.push_back(receiver.clone());
            Ok(())
        })
    }

    fn get(&self, id: Uuid) -> Result<watch::Receiver<Task>> {
        self.0
            .load()
            .iter()
            .find(|task| task.borrow().id == id)
            .cloned()
            .ok_or(Error::MISSING)
    }
}

type Accepted = Result<(StatusCode, Json<Value>)>;

fn submit(
    app: &App,
    container: String,
    operation: &'static str,
    work: impl FnOnce(&App, &str, &watch::Sender<Task>) -> Result<Option<Uuid>> + Send + 'static,
) -> Accepted {
    let lease = app.reserve_mutation(&container)?;
    let task = Task {
        id: Uuid::new_v4(),
        container: container.clone(),
        operation,
        status: "running",
        phase: "preparing",
        progress: None,
        file_id: None,
        error: None,
    };
    let (sender, receiver) = watch::channel(task.clone());
    app.tasks.insert(&receiver)?;
    let source = app.clone();
    let updates = sender.clone();
    let job = tokio::task::spawn_blocking(move || work(&source, &container, &updates));
    tokio::spawn(async move {
        let _lease = lease;
        let result = job.await.map_err(internal).and_then(std::convert::identity);
        sender.send_modify(|task| {
            match result {
                Ok(id) => {
                    task.file_id = id;
                    task.status = "completed";
                    task.progress = Some(100);
                }
                Err(error) => {
                    task.status = "failed";
                    task.error = Some(error.1);
                }
            }
            task.phase = task.status;
        });
    });
    Ok((StatusCode::ACCEPTED, data(task)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Install {
    file_id: Uuid,
    size_bytes: Option<u64>,
    #[serde(default)]
    force: bool,
}

pub async fn install(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(input): Json<Install>,
) -> Accepted {
    let archive = app.files.get(input.file_id)?;
    if input.size_bytes == Some(0) {
        return Err(Error::BAD);
    }
    submit(&app, name, "install", move |app, name, task| {
        let selected = ConfigEntry::prepare_install_home(Some(name), input.size_bytes.is_some())
            .map_err(internal)?;
        let config = selected.load_for_install().map_err(internal)?;
        task.send_modify(|task| task.phase = "installing");
        let operation = Operation::Install {
            archive: archive.path.clone(),
            size: input.size_bytes,
            force: input.force,
        };
        done(&request(&app.client, Some(config), operation)?)?;
        Ok(None)
    })
}

fn done(response: &Reply) -> Result<()> {
    if matches!(response, Reply::Done) {
        Ok(())
    } else {
        Err(Error::INTERNAL)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    format: Option<String>,
}

pub async fn backup(
    State(app): State<App>,
    Path(name): Path<String>,
    input: Option<Json<Backup>>,
) -> Accepted {
    let extension = input
        .and_then(|Json(input)| input.format)
        .unwrap_or_else(|| "zst".to_owned());
    if !matches!(extension.as_str(), "tar" | "xz" | "zst" | "zip") {
        return Err(Error::BAD);
    }
    archive(&app, name, extension, false)
}

pub async fn export(State(app): State<App>, Path(name): Path<String>) -> Accepted {
    archive(&app, name, "kurumi".to_owned(), true)
}

fn archive(app: &App, name: String, extension: String, export: bool) -> Accepted {
    submit(
        app,
        name,
        if export { "export" } else { "backup" },
        move |app, name, task| {
            let selected = entry(name)?;
            let artifact = app.files.reserve(&extension)?;
            let output = artifact.path.clone();
            let (config, operation) = if export {
                (selected.load_for_export(), Operation::Export { output })
            } else {
                (selected.load_config(), Operation::Backup { output })
            };
            task.send_modify(|task| task.phase = "archiving");
            done(&request(
                &app.client,
                Some(config.map_err(internal)?),
                operation,
            )?)?;
            let size = artifact.path.metadata().map_err(internal)?.len();
            app.files.publish(artifact, size).map(Some)
        },
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inspect {
    file_id: Uuid,
}

pub async fn inspect(State(app): State<App>, Json(input): Json<Inspect>) -> Result<Json<Value>> {
    let file = app.files.get(input.file_id)?;
    app.blocking(move |_| {
        let package = ContainerPackage::open(&file.path).map_err(|_| Error::BAD)?;
        let manifest = package.manifest();
        let paths = manifest.config.external_paths().into_iter().map(|path| path.key).collect::<Vec<_>>();
        Ok(data(json!({"name":manifest.config.container.name,"version":manifest.version,"rootfs_sha256":manifest.rootfs_sha256,"external_paths":paths})))
    }).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Import {
    file_id: Uuid,
    name: Option<String>,
    size_bytes: Option<u64>,
    #[serde(default)]
    mappings: BTreeMap<String, String>,
}

pub async fn import(State(app): State<App>, Json(input): Json<Import>) -> Accepted {
    let file = app.files.get(input.file_id)?;
    if input.size_bytes == Some(0) {
        return Err(Error::BAD);
    }
    let name = if let Some(name) = &input.name {
        name.clone()
    } else {
        let package = file.clone();
        app.blocking(move |_| {
            Ok(ContainerPackage::open(&package.path)
                .map_err(|_| Error::BAD)?
                .manifest()
                .config
                .container
                .name
                .clone())
        })
        .await?
    };
    submit(&app, name, "import", move |app, name, task| {
        import_package(app, name, task, &file, input)?;
        Ok(None)
    })
}

fn import_package(
    app: &App,
    name: &str,
    task: &watch::Sender<Task>,
    file: &Artifact,
    input: Import,
) -> Result<()> {
    let mut package = ContainerPackage::open(&file.path).map_err(|_| Error::BAD)?;
    let mappings = input
        .mappings
        .into_iter()
        .map(|(key, alias)| {
            let (_, path) = app
                .mappings
                .iter()
                .find(|(registered, _)| *registered == alias)
                .ok_or(Error::BAD)?;
            Ok((key, path.clone()))
        })
        .collect::<Result<Vec<_>>>()?;
    let pending = PendingImport::prepare_home(
        package.manifest().config.clone(),
        Some(name),
        &mappings,
        input.size_bytes.is_some(),
    )
    .map_err(|_| Error::BAD)?;
    task.send_modify(|task| task.phase = "verifying");
    let payload = package
        .verified_rootfs(pending.directory())
        .map_err(|_| Error::BAD)?;
    task.send_modify(|task| task.phase = "installing");
    let operation = Operation::Install {
        archive: payload.path().to_owned(),
        size: input.size_bytes,
        force: false,
    };
    done(&request(
        &app.client,
        Some(pending.config().clone()),
        operation,
    )?)?;
    payload.close().map_err(internal)?;
    pending.commit().map_err(internal)
}

pub async fn list(State(app): State<App>) -> Result<Json<Value>> {
    let tasks = app.tasks.0.load();
    Ok(data(
        tasks
            .iter()
            .rev()
            .map(|task| task.borrow().clone())
            .collect::<Vec<_>>(),
    ))
}

pub async fn detail(State(app): State<App>, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    Ok(data(&*app.tasks.get(id)?.borrow()))
}

pub async fn stream(State(app): State<App>, Path(id): Path<Uuid>) -> Result<Response> {
    let mut receiver = app.tasks.get(id)?;
    Ok(events::subscribe(&app, |sender| async move {
        loop {
            let task = receiver.borrow_and_update().clone();
            let kind = match task.status {
                "completed" => "task.completed",
                "failed" => "task.failed",
                _ => "task.updated",
            };
            sender.send(kind, &task, None).await?;
            if task.status != "running" {
                return Ok(());
            }
            receiver.changed().await.map_err(internal)?;
        }
    }))
}
