// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::collections::BTreeMap;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use kurumi_containerd_config::{Config, ConfigEntry, valid_name};
use kurumi_containerd_daemon::{Client, Operation, Request, Response};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{App, Error, Result, data, internal};

pub fn validate(name: &str) -> Result<()> {
    valid_name(name).then_some(()).ok_or(Error::BAD)
}

pub fn entry(name: &str) -> Result<ConfigEntry> {
    validate(name)?;
    ConfigEntry::list_home()
        .map_err(internal)?
        .into_iter()
        .find(|entry| entry.name == name)
        .ok_or(Error(
            StatusCode::NOT_FOUND,
            "CONTAINER_NOT_FOUND",
            "Container not found",
        ))
}

pub fn request(client: &Client, config: Option<Config>, operation: Operation) -> Result<Response> {
    client
        .request(&Request { config, operation })
        .map_err(|error| {
            if matches!(error, kurumi_containerd_error::RuntimeError::Message(_)) {
                internal(error)
            } else {
                Error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "DAEMON_UNAVAILABLE",
                    "Daemon unavailable",
                )
            }
        })
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Running {
    pub pid: i32,
    pub generation: u64,
    pub started_at_unix: u64,
    #[serde(skip)]
    pub init_start_time: u64,
}

pub fn running(client: &Client) -> Result<BTreeMap<String, Running>> {
    let Response::Containers(states) = request(client, None, Operation::List)? else {
        return Err(Error::INTERNAL);
    };
    Ok(states
        .into_iter()
        .map(|state| {
            (
                state.name,
                Running {
                    pid: state.init_pid,
                    generation: state.generation,
                    started_at_unix: state.started_at_unix,
                    init_start_time: state.init_start_time,
                },
            )
        })
        .collect())
}

pub async fn list(State(app): State<App>) -> Result<Json<Value>> {
    app.blocking(|client| {
        let entries = ConfigEntry::list_home().map_err(internal)?;
        let states = running(&client)?;
        Ok(data(entries.iter().map(|entry| {
            let active = states.get(&entry.name);
            json!({"name":entry.name, "active":active.is_some(), "pid":active.map(|state| state.pid)})
        }).collect::<Vec<_>>()))
    }).await
}

async fn operate(app: App, name: String, operation: Operation) -> Result<Json<Value>> {
    let lease = matches!(
        operation,
        Operation::Start { .. } | Operation::Restart { .. } | Operation::Stop
    )
    .then(|| app.reserve_mutation(&name))
    .transpose()?;
    app.blocking(move |client| {
        let _lease = lease;
        let selected = entry(&name)?;
        let config = if matches!(operation, Operation::Start { .. } | Operation::Restart { .. }) {
            if selected.load_config().map_err(internal)?.container.foreground {
                return Err(Error(StatusCode::CONFLICT,"FOREGROUND_REQUIRED","Foreground startup requires a terminal"));
            }
            selected.load_persistent().map_err(internal)?
        } else {
            selected.load_config().map_err(internal)?
        };
        if matches!(operation, Operation::Pid | Operation::Stop | Operation::Start { .. })
            && running(&client)?.contains_key(&name) == matches!(operation, Operation::Start { .. }) {
            return Err(Error::CONFLICT);
        }
        Ok(data(match request(&client, Some(config), operation)? {
            Response::Info(info) => json!({
                "name":info.name, "active":info.active, "pid":info.init_pid, "uuid":info.uuid,
                "isolation":info.isolation,"init_system":info.init_system,"generation":info.generation,
                "uptime_seconds":info.uptime_seconds,"memory_kb":info.memory_kb,"processes":info.processes
            }),
            Response::Pid(pid) => json!({"name":name,"pid":pid}),
            Response::Started {state, ..} => json!({"name":name,"active":true,"pid":state.init_pid}),
            Response::Done => json!({"name":name,"active":false}),
            _ => return Err(Error::INTERNAL),
        }))
    }).await
}

pub async fn info(State(app): State<App>, Path(name): Path<String>) -> Result<Json<Value>> {
    operate(app, name, Operation::Info).await
}

pub async fn pid(State(app): State<App>, Path(name): Path<String>) -> Result<Json<Value>> {
    operate(app, name, Operation::Pid).await
}

pub async fn start(State(app): State<App>, Path(name): Path<String>) -> Result<Json<Value>> {
    operate(app, name, Operation::Start { foreground: false }).await
}

pub async fn stop(State(app): State<App>, Path(name): Path<String>) -> Result<Json<Value>> {
    operate(app, name, Operation::Stop).await
}

pub async fn restart(State(app): State<App>, Path(name): Path<String>) -> Result<Json<Value>> {
    operate(app, name, Operation::Restart { foreground: false }).await
}
