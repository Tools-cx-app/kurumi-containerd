mod client;
pub mod files;
mod sse;

use futures_util::try_join;
use serde::Deserialize;
use tessera_ui::{Model, ModelInit, State, Task, spawn_local};
use wasm_bindgen::prelude::*;

use crate::res::I18N;
use crate::state::{Action, Container, Line, Page, Store, Task as ArchiveTask};
use client::{Client, Error, Result};
use sse::{Feed, watch};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = kurumi)]
    async fn login(message: &str) -> JsValue;
    #[wasm_bindgen(js_namespace = kurumi)]
    fn connected();
}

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
    client: Option<Client>,
    subscription: Option<Task>,
    operations: Vec<Task>,
}

impl ModelInit for Session {
    fn init() -> Self {
        Self {
            store: State::new(Store::default()),
            page: State::new(None),
            client: None,
            subscription: None,
            operations: Vec::new(),
        }
    }
}

pub type App = Model<Session>;

pub async fn sign_in(app: App) {
    let store = app.with(|s| s.store);
    loop {
        let message = store.with(|s| s.notice.map(|id| I18N.text(id)).unwrap_or_default());
        let token = login(&message).await.as_string().unwrap_or_default();
        let client = Client::new(token.trim());
        let result = async {
            if client.get::<Health>("health").await?.status != "ok" {
                return Err(Error("invalid"));
            }
            client.get::<Version>("version").await
        }
        .await;
        match result {
            Ok(version) => {
                app.with_mut(|s| s.client = Some(client));
                store.with_mut(|s| s.version = version.version);
                open(app, Page::Overview);
                connected();
                return;
            }
            Err(error) => store.with_mut(|s| s.notice = Some(error.0)),
        }
    }
}

pub fn logout(app: App, notice: Option<&'static str>) {
    app.with_mut(|s| {
        s.client = None;
        s.subscription = None;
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
        // Dropping this task also drops its readers, retry timers and fetch controllers.
        s.subscription = None;
        let store = s.store;
        store.with_mut(Store::open);
        s.page.set(Some(page.clone()));
        s.subscription = Some(spawn_local(async move {
            if let Err(error) = load(&client, store, page).await {
                store.with_mut(|s| s.reconnecting = 0);
                report(app, error);
            }
        }));
    });
}

async fn load(client: &Client, store: State<Store>, page: Page) -> Result<()> {
    let status: Status = client.get("daemon/status").await?;
    store.with_mut(|s| {
        s.available = status.available;
        s.read_only = status.read_only;
    });
    if !status.available
        && !matches!(
            page,
            Page::Logs(_) | Page::Tasks | Page::Task(_) | Page::System
        )
    {
        return Err(Error("offline"));
    }
    match page {
        Page::Overview | Page::Containers | Page::Migration => {
            let list = client.get("containers").await?;
            store.with_mut(|s| s.containers = Some(list));
            let events = watch(client, store, Feed::Events, "events");
            if page == Page::Overview {
                // The stats stream starts with the same snapshot as GET /stats.
                try_join!(events, watch(client, store, Feed::Stats, "stats/stream"))?;
            } else {
                events.await?;
            }
        }
        Page::Detail(name) => {
            let path = format!("containers/{name}");
            let info = client.get(&path).await?;
            store.with_mut(|s| s.detail = Some(info));
            let stats = format!("{path}/stats/stream");
            try_join!(
                watch(client, store, Feed::Detail, &stats),
                watch(client, store, Feed::Identity(name), "events")
            )?;
        }
        Page::Logs(source) => {
            let path = source.path();
            let lines: Vec<Line> = client.get(&format!("{path}?tail=200")).await?;
            store.with_mut(|s| s.logs = lines.into());
            watch(
                client,
                store,
                Feed::Logs,
                &format!("{path}/stream?tail=200"),
            )
            .await?;
        }
        Page::Tasks => {
            let tasks = client.get("tasks").await?;
            store.with_mut(|s| s.tasks = Some(tasks));
        }
        Page::Task(id) => {
            let path = format!("tasks/{id}");
            let task: ArchiveTask = match client.get(&path).await {
                Err(Error("missing")) => {
                    let tasks = client.get("tasks").await?;
                    store.with_mut(|s| s.tasks = Some(tasks));
                    return Err(Error("task-missing"));
                }
                other => other?,
            };
            let running = task.status == "running";
            store.with_mut(|s| s.task = Some(task));
            if running {
                watch(client, store, Feed::Task, &format!("{path}/stream")).await?;
            }
        }
        Page::System if status.available => {
            let report = client.get("check").await?;
            store.with_mut(|s| s.report = Some(report));
        }
        Page::System => {}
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
