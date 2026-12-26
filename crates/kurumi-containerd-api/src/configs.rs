use std::{collections::HashSet, sync::Arc};

use arc_swap::ArcSwap;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    routing::{get, post},
};
use kurumi_containerd_config::{ConfigEntry, ConfigError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{App, Error, Result, containers, data, internal, try_rcu};

// Keep a name reserved through the blocking work, even if the HTTP client leaves.
#[derive(Default)]
pub struct Mutations(Arc<ArcSwap<HashSet<String>>>);

pub struct Lease(Arc<ArcSwap<HashSet<String>>>, String);

impl Mutations {
    pub fn reserve(&self, name: &str) -> Result<Lease> {
        containers::validate(name)?;
        try_rcu(&self.0, |names| {
            if !names.insert(name.to_owned()) {
                return Err(Error::CONFLICT);
            }
            Ok(())
        })?;
        Ok(Lease(self.0.clone(), name.to_owned()))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.rcu(|current| {
            let mut names = current.as_ref().clone();
            names.remove(&self.1);
            names
        });
    }
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/{name}", get(read).post(create).put(update).delete(remove))
        .route("/{name}/validate", post(validate))
        // Updates carry both the original JSON value and the edited source.
        .layer(DefaultBodyLimit::max(1024 * 1024))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    source: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    previous: Value,
    source: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Original {
    previous: Value,
}

fn entry(app: &App, name: String) -> Result<ConfigEntry> {
    ConfigEntry::in_home(&app.home, name).map_err(|_| Error::BAD)
}

async fn read(State(app): State<App>, Path(name): Path<String>) -> Result<Json<Value>> {
    let selected = entry(&app, name)?;
    app.blocking(move |_| {
        Ok(data(
            selected.source().map_err(internal)?.ok_or(Error::MISSING)?,
        ))
    })
    .await
}

async fn validate(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(input): Json<Draft>,
) -> Result<Json<Value>> {
    let selected = entry(&app, name)?;
    app.blocking(move |_| {
        let error = selected
            .validate_source(&input.source)
            .err()
            .map(|e| e.to_string());
        Ok(data(json!({"valid": error.is_none(), "error":error})))
    })
    .await
}

async fn create(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(input): Json<Draft>,
) -> Result<Json<Value>> {
    edit(app, name, None, Some(input.source)).await
}

async fn update(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(input): Json<Update>,
) -> Result<Json<Value>> {
    edit(app, name, Some(input.previous), Some(input.source)).await
}

async fn remove(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(input): Json<Original>,
) -> Result<Json<Value>> {
    edit(app, name, Some(input.previous), None).await
}

async fn edit(
    app: App,
    name: String,
    previous: Option<Value>,
    source: Option<String>,
) -> Result<Json<Value>> {
    let lease = app.mutations.reserve(&name)?;
    let selected = entry(&app, name)?;
    app.blocking(move |client| {
        let _lease = lease;
        if containers::running(&client)?.contains_key(&selected.name) {
            return Err(Error::CONFLICT);
        }
        match selected.edit(previous.as_ref(), source.as_deref()) {
            Ok(true) => Ok(data(json!({"valid":true,"name":selected.name}))),
            Ok(false) => Err(Error::CONFLICT),
            Err(ConfigError::Invalid(error)) => Ok(data(json!({"valid":false,"error":error}))),
            Err(error) => Err(internal(error)),
        }
    })
    .await
}
