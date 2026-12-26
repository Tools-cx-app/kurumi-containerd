// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::collections::{HashMap, HashSet};

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{App, Error, Result, commands::capture, data};

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Manager {
    #[default]
    Servicectl,
    OpenRc,
    Systemd,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    #[serde(default)]
    manager: Manager,
    action: String,
    unit: Option<String>,
}

fn valid_unit(name: &str) -> bool {
    name.len() <= 255
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._@:-".contains(&b))
}

impl Service {
    fn command(&self) -> Result<Vec<&str>> {
        let action = self.action.as_str();
        if !matches!(
            action,
            "status" | "start" | "stop" | "restart" | "enable" | "disable"
        ) {
            return Err(Error::BAD);
        }
        let unit = self
            .unit
            .as_deref()
            .filter(|s| valid_unit(s))
            .ok_or(Error::BAD)?;
        Ok(match (self.manager, action) {
            (Manager::Servicectl, "status") => vec!["servicectl", "status", unit, "--json"],
            (Manager::Servicectl, _) => vec!["servicectl", action, unit],
            (Manager::OpenRc, "enable") => vec!["rc-update", "add", unit, "default"],
            (Manager::OpenRc, "disable") => vec!["rc-update", "del", unit, "default"],
            (Manager::OpenRc, _) => vec!["rc-service", unit, action],
            (Manager::Systemd, _) if unit.ends_with(".service") => vec![
                "systemctl",
                "--system",
                "--no-ask-password",
                "--no-pager",
                "--full",
                action,
                "--",
                unit,
            ],
            (Manager::Systemd, _) => return Err(Error::BAD),
        })
    }
}

#[derive(Deserialize, Serialize)]
struct ServiceUnit {
    unit: String,
    #[serde(alias = "active")]
    runtime_state: String,
    #[serde(default)]
    enabled_state: String,
    description: Option<String>,
}

const INVALID_LIST: Error = Error(
    StatusCode::BAD_GATEWAY,
    "INVALID_SERVICE_LIST",
    "Unexpected service manager output",
);

fn systemd_units(runtime: &str, startup: &str) -> Result<Vec<ServiceUnit>> {
    #[derive(Deserialize)]
    struct UnitFile {
        unit_file: String,
        state: String,
    }

    let mut units: Vec<ServiceUnit> = serde_json::from_str(runtime).map_err(|_| INVALID_LIST)?;
    let files: Vec<UnitFile> = serde_json::from_str(startup).map_err(|_| INVALID_LIST)?;
    let mut states: HashMap<_, _> = files
        .into_iter()
        .map(|file| (file.unit_file, file.state))
        .collect();
    for unit in &mut units {
        unit.enabled_state = states
            .remove(&unit.unit)
            .unwrap_or_else(|| "unknown".into());
    }
    // Unloaded unit files are still available for startup and manual activation.
    units.extend(states.into_iter().map(|(unit, enabled_state)| ServiceUnit {
        unit,
        runtime_state: "inactive".into(),
        enabled_state,
        description: None,
    }));
    units.retain(|u| u.unit.ends_with(".service") && valid_unit(&u.unit));
    Ok(units)
}

fn openrc_units(runtime: &str, startup: &str) -> Result<Vec<ServiceUnit>> {
    // Stacked runlevels have their own sections and are not direct default members.
    let (_, default) = startup.split_once("[default]").ok_or(INVALID_LIST)?;
    let enabled: HashSet<_> = default
        .lines()
        .take_while(|line| !line.trim_start().starts_with('['))
        .filter_map(|line| line.split_once('=').map(|(name, _)| name.trim()))
        .collect();
    let mut units = Vec::new();
    for line in runtime.lines().filter(|line| !line.trim().is_empty()) {
        let (name, value) = line.split_once('=').ok_or(INVALID_LIST)?;
        let name = name.trim();
        // rc-status can append supervision statistics after the state.
        let state = value.split_whitespace().next().ok_or(INVALID_LIST)?;
        if valid_unit(name) {
            units.push(ServiceUnit {
                unit: name.into(),
                runtime_state: state.into(),
                enabled_state: if enabled.contains(name) {
                    "enabled"
                } else {
                    "disabled"
                }
                .into(),
                description: None,
            });
        }
    }
    Ok(units)
}

async fn list(app: &App, name: &str, manager: Manager) -> Result<Json<Value>> {
    let (runtime, startup): (&[&str], &[&str]) = match manager {
        Manager::Servicectl => {
            return Ok(data(
                capture(app, name, &["servicectl", "list", "--json"]).await?,
            ));
        }
        Manager::OpenRc => (
            &["rc-status", "--format", "ini", "--servicelist"],
            &["rc-status", "--format", "ini", "default"],
        ),
        Manager::Systemd => (
            &[
                "systemctl",
                "--system",
                "--no-pager",
                "--no-legend",
                "--output=json",
                "--type=service",
                "--all",
                "list-units",
            ],
            &[
                "systemctl",
                "--system",
                "--no-pager",
                "--no-legend",
                "--output=json",
                "--type=service",
                "list-unit-files",
            ],
        ),
    };
    let (runtime, startup) =
        tokio::try_join!(capture(app, name, runtime), capture(app, name, startup))?;
    if runtime.status != 0 {
        return Ok(data(runtime));
    }
    if startup.status != 0 {
        return Ok(data(startup));
    }
    let mut units = if manager == Manager::OpenRc {
        openrc_units(&runtime.output, &startup.output)?
    } else {
        systemd_units(&runtime.output, &startup.output)?
    };
    units.sort_unstable_by(|a, b| a.unit.cmp(&b.unit));
    Ok(data(json!({"status": 0, "output": "", "units": units})))
}

pub async fn run(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(service): Json<Service>,
) -> Result<Json<Value>> {
    if service.action == "list" && service.unit.is_none() {
        return list(&app, &name, service.manager).await;
    }
    let command = service.command()?;
    Ok(data(capture(&app, &name, &command).await?))
}
