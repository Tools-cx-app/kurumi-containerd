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
use crate::{components::tr, state::Store};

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
}

impl Reply {
    fn message(&self) -> String {
        if matches!(self.status, 126 | 127) {
            return tr("no-servicectl");
        }
        let output = self.output.trim();
        format!(
            "{} {} · {}",
            tr("exit-code"),
            self.status,
            &output[..output.floor_char_boundary(2048)]
        )
    }
}

async fn command(client: &Client, name: &str, action: &str, unit: Option<&str>) -> Result<Reply> {
    client
        .post(
            &format!("containers/{name}/services"),
            &json!({"action":action,"unit":unit}),
        )
        .await
}

async fn list(client: &Client, name: &str) -> Result<Services> {
    #[derive(Deserialize)]
    struct List {
        units: Option<Vec<Unit>>,
    }
    let result = command(client, name, "list", None).await?;
    let mut services = Services::default();
    if result.status == 0 {
        let list: List = serde_json::from_str(&result.output)?;
        services.units = Rc::new(list.units.unwrap_or_default());
    } else {
        services.message = result.message();
    }
    Ok(services)
}

pub(super) async fn load(client: &Client, store: State<Store>, name: &str) -> Result<()> {
    if store.with(|s| s.read_only) {
        return Err(Error("read-only"));
    }
    let services = list(client, name).await?;
    store.with_mut(|s| s.services = Some(services));
    Ok(())
}

async fn update(
    client: &Client,
    store: State<Store>,
    name: &str,
    unit: &str,
    action: &str,
) -> Result<()> {
    let status = command(client, name, "status", Some(unit));
    let (units, reply) = if action == "status" {
        (None, status.await?)
    } else {
        let reply = command(client, name, action, Some(unit)).await?;
        store.with_mut(|s| s.services.as_mut().unwrap().message = reply.message());
        let (refreshed, reply) = try_join!(list(client, name), status)?;
        (Some(refreshed.units), reply)
    };
    let status = serde_json::from_str::<Status>(&reply.output);
    store.with_mut(|s| {
        let services = s.services.as_mut().unwrap();
        if let Some(units) = units {
            services.units = units;
        }
        if let Ok(status) = status {
            services.summary = Some(Rc::new(status.summary));
        } else {
            services.message = reply.message();
        }
    });
    Ok(())
}

pub fn run(app: App, name: String, unit: String, action: &'static str) {
    app.with_mut(|session| {
        let Some(client) = session.client.clone() else {
            return;
        };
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
            let result = update(&client, store, &name, &unit, action).await;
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
