// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::rc::Rc;

use futures_util::try_join;
use serde::Deserialize;
use serde_json::json;
use tessera_ui::{State, spawn_local};

use super::{
    App,
    client::{Client, Error, Result},
    report,
};
use crate::{
    components::tr,
    state::{Page, ServiceManager, Store},
};

#[derive(Deserialize)]
pub struct Unit {
    pub unit: String,
    pub runtime_state: String,
    pub enabled_state: String,
    pub description: Option<String>,
}

#[derive(Deserialize)]
pub struct Summary {
    pub runtime_state: Option<String>,
    pub aggregate_health: Option<String>,
    pub enabled_state: Option<String>,
    pub main_pid: Option<u64>,
}

#[derive(Deserialize)]
struct Status {
    summary: Summary,
}

#[derive(Default)]
pub struct Services {
    pub units: Rc<Vec<Unit>>,
    pub selected: Option<String>,
    pub summary: Option<Rc<Summary>>,
    pub message: String,
    pub busy: bool,
}

#[derive(Deserialize)]
struct Reply {
    status: i32,
    output: String,
    units: Option<Vec<Unit>>,
}

impl Reply {
    fn message(&self, manager: ServiceManager) -> String {
        if matches!(self.status, 126 | 127) {
            return tr(match manager {
                ServiceManager::Servicectl => "no-servicectl",
                ServiceManager::OpenRc => "no-openrc",
                ServiceManager::Systemd => "no-systemd",
            });
        }
        let output = self.output.trim();
        let output = &output[..output.floor_char_boundary(2048)];
        if output.is_empty() {
            format!("{} {}", tr("exit-code"), self.status)
        } else if self.status == 0 {
            output.to_owned()
        } else {
            format!("{} {} · {output}", tr("exit-code"), self.status)
        }
    }
}

async fn command(
    client: &Client,
    name: &str,
    manager: ServiceManager,
    action: &str,
    unit: Option<&str>,
) -> Result<Reply> {
    client
        .post(
            &format!("containers/{name}/services"),
            &json!({"manager":manager,"action":action,"unit":unit}),
        )
        .await
}

async fn list(client: &Client, name: &str, manager: ServiceManager) -> Result<Services> {
    #[derive(Deserialize)]
    struct List {
        units: Option<Vec<Unit>>,
    }
    let result = command(client, name, manager, "list", None).await?;
    let mut services = Services::default();
    if result.status != 0 {
        services.message = result.message(manager);
    } else if manager == ServiceManager::Servicectl {
        let list: List = serde_json::from_str(&result.output)?;
        services.units = Rc::new(list.units.unwrap_or_default());
    } else {
        services.units = Rc::new(result.units.ok_or(Error("invalid-service-list"))?);
    }
    Ok(services)
}

pub(super) async fn load(
    client: &Client,
    store: State<Store>,
    name: &str,
    manager: ServiceManager,
) -> Result<()> {
    if store.with(|s| s.read_only) {
        return Err(Error("read-only"));
    }
    let services = list(client, name, manager).await?;
    store.with_mut(|s| s.services = Some(services));
    Ok(())
}

async fn update(
    client: &Client,
    store: State<Store>,
    name: &str,
    manager: ServiceManager,
    unit: &str,
    action: &str,
) -> Result<()> {
    let status = command(client, name, manager, "status", Some(unit));
    let (refresh, reply) = if action == "status" {
        (None, status.await?)
    } else {
        let reply = command(client, name, manager, action, Some(unit)).await?;
        store.with_mut(|s| s.services.as_mut().unwrap().message = reply.message(manager));
        let (refreshed, reply) = try_join!(list(client, name, manager), status)?;
        (Some(refreshed), reply)
    };
    store.with_mut(|s| {
        let services = s.services.as_mut().unwrap();
        if let Some(refresh) = refresh {
            if refresh.message.is_empty() {
                services.units = refresh.units;
            } else {
                services.message.push('\n');
                services.message.push_str(&refresh.message);
            }
        }
        if manager == ServiceManager::Servicectl
            && let Ok(status) = serde_json::from_str::<Status>(&reply.output)
        {
            services.summary = Some(Rc::new(status.summary));
        } else {
            if !services.message.is_empty() {
                services.message.push('\n');
            }
            services.message.push_str(&reply.message(manager));
        }
    });
    Ok(())
}

pub fn run(app: App, mut unit: String, action: &'static str) {
    app.with_mut(|session| {
        let Some(client) = session.client.clone() else {
            return;
        };
        let Some(Page::Services(name, manager)) = session.page.get() else {
            return;
        };
        if manager == ServiceManager::Systemd && !unit.contains('.') {
            unit.push_str(".service");
        }
        let store = session.store;
        if !store.with(|s| {
            s.writable(&name) && s.services.as_ref().is_some_and(|services| !services.busy)
        }) {
            return;
        }
        store.with_mut(|s| {
            s.notice = None;
            let services = s.services.as_mut().unwrap();
            services.busy = true;
            services.summary = None;
            services.message.clear();
            services.selected = Some(unit.clone());
        });
        session.subscription = Some(spawn_local(async move {
            let result = update(&client, store, &name, manager, &unit, action).await;
            store.with_mut(|s| s.services.as_mut().unwrap().busy = false);
            if let Err(error) = result {
                report(
                    app,
                    if error == Error("bad-request") {
                        Error("invalid-unit")
                    } else {
                        error
                    },
                );
            }
        }));
    });
}
