// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

mod client;
pub mod config;
pub mod files;
pub mod services;
mod sse;
pub mod terminal;

use std::rc::Rc;

use futures_util::try_join;
use serde::Deserialize;
use tessera_ui::{Model, ModelInit, State, Task, spawn_local};

use crate::state::{Action, Container, Logs, Page, Statistics, Store, Task as ArchiveTask};
use client::{Client, Error, Result};
use sse::{Feed, watch};

#[derive(Deserialize)]
struct Health {
    status: String,
}

#[derive(Deserialize)]
struct Version {
    version: String,
}

#[derive(Deserialize)]
struct Status {
    available: bool,
    #[serde(default)]
    read_only: bool,
}

pub struct Session {
    pub store: State<Store>,
    pub page: State<Option<Page>>,
    pub stats: State<Statistics>,
    pub logs: State<Logs>,
    pub task: State<Option<ArchiveTask>>,
    pub draft: config::Draft,
    client: Option<Client>,
    subscription: Option<Task>,
    terminal: Option<Task>,
    operations: Vec<Task>,
}

impl ModelInit for Session {
    fn init() -> Self {
        Self {
            store: State::new(Store::default()),
            page: State::new(None),
            stats: State::new(Statistics::default()),
            logs: State::new(Logs::default()),
            task: State::new(None),
            draft: config::Draft {
                value: serde_json::Value::Null,
                json: State::new(config::json_controller()),
            },
            client: None,
            subscription: None,
            terminal: None,
            operations: Vec::new(),
        }
    }
}

pub type App = Model<Session>;

impl Session {
    fn leave_page(&mut self) {
        self.terminal = None;
        // Drop the stream and pending fetches before clearing their data.
        self.subscription = None;
        match self.page.get() {
            Some(Page::Overview | Page::Detail(_)) => self.stats.set(Statistics::default()),
            Some(Page::Logs(_)) => self.logs.set(Logs::default()),
            Some(Page::Task(_)) => self.task.set(None),
            Some(Page::Config(_)) => self.draft.clear(),
            _ => (),
        }
    }
}

pub async fn sign_in(app: App, token: &str) {
    let store = app.with(|s| s.store);
    let client = Client::new(token.trim());
    let result = try_join!(
        client.get::<Health>("health"),
        client.get::<Version>("version")
    );
    match result {
        Ok((health, version)) if health.status == "ok" => {
            app.with_mut(|s| s.client = Some(client));
            store.with_mut(|s| s.version = version.version);
            open(app, Page::Overview);
        }
        Ok(_) => store.with_mut(|s| s.notice = Some("invalid")),
        Err(error) => store.with_mut(|s| s.notice = Some(error.0)),
    }
}

pub fn logout(app: App, notice: Option<&'static str>) {
    app.with_mut(|s| {
        s.client = None;
        s.leave_page();
        s.operations.clear();
        s.store.set(Store {
            notice,
            ..Store::default()
        });
        s.page.set(None);
    });
}

fn report(app: App, Error(message): Error) {
    if message == "unauthorized" {
        logout(app, Some(message));
        return;
    }
    app.with(|s| s.store).with_mut(|s| {
        s.notice = Some(message);
        if message == "read-only" {
            s.read_only = true;
        }
        if message == "offline" {
            s.available = false;
        }
    });
}

pub fn open(app: App, page: Page) {
    app.with_mut(|s| {
        let Some(client) = s.client.clone() else {
            return;
        };
        s.leave_page();
        let store = s.store;
        store.with_mut(Store::open);
        s.page.set_if_changed(Some(page.clone()));
        s.subscription = Some(spawn_local(async move {
            if let Err(error) = load(&client, app, page).await {
                store.with_mut(|s| s.reconnecting = 0);
                report(app, error);
            }
        }));
    });
}

async fn daemon_status(client: &Client, store: State<Store>, allow_offline: bool) -> Result<bool> {
    let status: Status = client.get("daemon/status").await?;
    if store.with(|s| s.available != status.available || s.read_only != status.read_only) {
        store.with_mut(|s| {
            s.available = status.available;
            s.read_only = status.read_only;
        });
    }
    if !status.available && !allow_offline {
        return Err(Error("offline"));
    }
    Ok(status.available)
}

async fn load(client: &Client, app: App, page: Page) -> Result<()> {
    let (store, stats, logs, task) = app.with(|s| (s.store, s.stats, s.logs, s.task));
    let allow_offline = matches!(
        page,
        Page::Logs(_) | Page::Tasks | Page::Task(_) | Page::System
    );
    let status = daemon_status(client, store, allow_offline);
    match page {
        Page::Config(name) => {
            status.await?;
            config::load(client, app, name).await?;
        }
        Page::Services(name, manager) => {
            status.await?;
            services::load(client, store, &name, manager).await?;
        }
        Page::Overview | Page::Containers | Page::Migration => {
            let (_, list) = try_join!(status, client.get("containers"))?;
            store.with_mut(|s| s.containers = Some(list));
            let events = watch(client, store, Feed::Events, "events");
            if page == Page::Overview {
                // The stats stream starts with the same snapshot as GET /stats.
                try_join!(
                    events,
                    watch(client, store, Feed::Stats(stats), "stats/stream")
                )?;
            } else {
                events.await?;
            }
        }
        Page::Detail(name) => {
            let path = format!("containers/{name}");
            let (_, info) = try_join!(status, client.get(&path))?;
            store.with_mut(|s| s.detail = Some(info));
            let stream = format!("{path}/stats/stream");
            try_join!(
                watch(client, store, Feed::Detail(stats), &stream),
                watch(client, store, Feed::Identity(name), "events")
            )?;
        }
        Page::Logs(source) => {
            let path = format!("{}/stream?tail=200", source.path());
            try_join!(status, watch(client, store, Feed::Logs(logs), &path))?;
        }
        Page::Tasks => {
            let (_, tasks) = try_join!(status, client.get("tasks"))?;
            store.with_mut(|s| s.tasks = Some(Rc::new(tasks)));
        }
        Page::Task(id) => {
            // The first SSE event also carries the final state of a finished task.
            let path = format!("tasks/{id}/stream");
            match try_join!(status, watch(client, store, Feed::Task(task), &path)) {
                Err(Error("missing")) => {
                    let tasks = client.get("tasks").await?;
                    store.with_mut(|s| s.tasks = Some(Rc::new(tasks)));
                    return Err(Error("task-missing"));
                }
                other => other?,
            };
        }
        Page::System => {
            if status.await? {
                let report = client.get("check").await?;
                store.with_mut(|s| s.report = Some(Rc::new(report)));
            }
        }
    }
    Ok(())
}

pub fn operate(app: App, name: String, action: Action) {
    app.with_mut(|session| {
        let Some(client) = session.client.clone() else {
            return;
        };
        let store = session.store;
        if !store.with(|s| s.writable(&name)) {
            return;
        }
        store.with_mut(|s| {
            s.notice = None;
            s.busy.push(name.clone());
        });
        session.operations.retain(|task| !task.is_finished());
        session.operations.push(spawn_local(async move {
            let path = format!("containers/{name}");
            let url = format!("{path}/{}", action.verb());
            let result = client.post::<Container>(&url, &serde_json::json!({})).await;
            if let Err(error @ Error("unauthorized" | "read-only")) = result {
                store.with_mut(|s| s.busy.retain(|busy| busy != &name));
                report(app, error);
                return;
            }
            // Never replay a timed-out write. Reconcile even after a conflict.
            let refreshed: Result<Container> = client.get(&path).await;
            let selected = app.with(|s| s.page.get()) == Some(Page::Detail(name.clone()));
            store.with_mut(|s| {
                s.busy.retain(|busy| busy != &name);
                if let Ok(info) = &refreshed {
                    if selected {
                        s.detail = Some(info.clone());
                    }
                    if let Some(item) = s
                        .containers
                        .iter_mut()
                        .flatten()
                        .find(|item| item.name == name)
                    {
                        *item = info.clone();
                    }
                }
            });
            if matches!(refreshed, Err(Error("unauthorized"))) {
                logout(app, Some("unauthorized"));
            } else if let Err(error) = result.and(refreshed) {
                report(app, error);
            }
        }));
    });
}
