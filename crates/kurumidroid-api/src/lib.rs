// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read, Write},
    net::SocketAddr,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use arc_swap::ArcSwap;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    serve::Listener,
};
use kurumidroid_abi::{
    fs::{OPEN_NOFOLLOW, OPEN_NONBLOCK},
    process::effective_uid,
};
use kurumidroid_config::{ConfigEntry, ListenConfig, WebUiConfig};
use kurumidroid_daemon::{Client, LogReceivers, Operation, Response as Reply};
use kurumidroid_error::{ErrorContext as _, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{
    net::{TcpListener, TcpStream},
    signal::unix::{SignalKind, signal},
    sync::{Semaphore, watch},
};
use tokio_util::io::InspectReader;

mod commands;
mod configs;
mod containers;
mod events;
mod files;
mod logs;
mod monitor;
mod services;
mod tasks;
mod terminals;
mod webui;

#[cfg(test)]
#[path = "../tests/unit/routes.rs"]
mod tests;

type App = Arc<Server>;
type Result<T> = std::result::Result<T, Error>;

// Retry successful edits on contention, but never publish a rejected edit.
// Keep external work outside the callback.
fn try_rcu<T>(state: &ArcSwap<T>, edit: impl Fn(&mut T) -> Result<()>) -> Result<()>
where
    T: Clone,
{
    let mut current = state.load();
    loop {
        let mut next = current.as_ref().clone();
        edit(&mut next)?;
        let previous = state.compare_and_swap(&current, Arc::new(next));
        if Arc::ptr_eq(&previous, &current) {
            return Ok(());
        }
        current = previous;
    }
}

struct Server {
    home: PathBuf,
    mutations: ArcSwap<HashSet<String>>,
    terminals: terminals::Terminals,
    client: Client,
    token: [u8; 32],
    read_only: bool,
    mappings: Vec<(String, PathBuf)>,
    workers: Arc<Semaphore>,
    shutdown: watch::Sender<bool>,
    logs: logs::Logs,
    monitor: monitor::Monitor,
    files: files::Storage,
    tasks: tasks::Tasks,
}

impl Server {
    fn new(
        client: Client,
        token: [u8; 32],
        read_only: bool,
        mappings: Vec<(String, PathBuf)>,
        home: PathBuf,
    ) -> App {
        Arc::new(Self {
            home: home.clone(),
            mutations: ArcSwap::default(),
            terminals: terminals::Terminals::default(),
            client,
            token,
            read_only,
            mappings,
            workers: Arc::new(Semaphore::new(8)),
            shutdown: watch::channel(false).0,
            logs: logs::Logs::default(),
            monitor: monitor::Monitor::default(),
            files: files::Storage::new(home),
            tasks: tasks::Tasks::default(),
        })
    }

    async fn blocking<T>(
        &self,
        work: impl FnOnce(Client) -> Result<T> + Send + 'static,
    ) -> Result<T>
    where
        T: Send + 'static,
    {
        let permit = self
            .workers
            .clone()
            .try_acquire_owned()
            .map_err(|_| Error::BUSY)?;
        let client = self.client.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            work(client)
        })
        .await
        .map_err(internal)?
    }
}

#[derive(Debug, Clone, Copy)]
struct Error(StatusCode, &'static str, &'static str);

impl Error {
    const BAD: Self = Self(StatusCode::BAD_REQUEST, "BAD_REQUEST", "Invalid request");
    const MISSING: Self = Self(StatusCode::NOT_FOUND, "NOT_FOUND", "Resource not found");
    const CONFLICT: Self = Self(
        StatusCode::CONFLICT,
        "CONFLICT",
        "Operation conflicts with current state",
    );
    const BUSY: Self = Self(StatusCode::TOO_MANY_REQUESTS, "BUSY", "Server busy");
    const INTERNAL: Self = Self(
        StatusCode::INTERNAL_SERVER_ERROR,
        "INTERNAL_ERROR",
        "Operation failed",
    );
    const TIMEOUT: Self = Self(
        StatusCode::GATEWAY_TIMEOUT,
        "TIMEOUT",
        "Timed out; operation may still be running",
    );
}

fn internal(error: impl std::fmt::Display) -> Error {
    tracing::warn!(%error, "API operation failed");
    Error::INTERNAL
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (
            self.0,
            Json(json!({"error":{"code":self.1,"message":self.2}})),
        )
            .into_response()
    }
}

fn data(value: impl serde::Serialize) -> Json<Value> {
    Json(json!({"data":value}))
}

fn token_file_digest(path: &Path) -> kurumidroid_error::Result<[u8; 32]> {
    let file = File::options()
        .read(true)
        .custom_flags(OPEN_NOFOLLOW | OPEN_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.uid() == 0
            && metadata.mode().trailing_zeros() >= 6
            && metadata.nlink() == 1,
        "API token must be a private root-owned regular file with one link"
    );
    let mut text = String::new();
    file.take(1027).read_to_string(&mut text)?;
    let token = text.trim_end_matches(['\r', '\n']);
    ensure!(
        text.len() < 1027
            && (32..=1024).contains(&token.len())
            && token.bytes().all(|byte| byte.is_ascii_graphic()),
        "expected 32 to 1024 printable non-space ASCII token bytes"
    );
    Ok(Sha256::digest(token).into())
}

async fn guard(State(app): State<App>, request: Request, next: Next) -> Response {
    let authorized = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.as_bytes().strip_prefix(b"Bearer "))
        .is_some_and(|value| Sha256::digest(value).as_slice() == app.token);
    if !authorized {
        return Error(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "Bearer token required",
        )
        .into_response();
    }
    if app.read_only && !matches!(*request.method(), Method::GET | Method::HEAD) {
        return Error(StatusCode::FORBIDDEN, "READ_ONLY", "API is read-only").into_response();
    }
    let upload = request.uri().path() == "/api/v1/files" && request.method() == Method::POST;
    let duration = Duration::from_secs(if upload { 3600 } else { 60 });
    let Ok(mut response) = tokio::time::timeout(duration, next.run(request)).await else {
        return Error::TIMEOUT.into_response();
    };
    if response.status().is_client_error()
        && response
            .headers()
            .get(header::CONTENT_TYPE)
            .is_none_or(|value| value != "application/json")
    {
        let status = response.status();
        response = Error(
            status,
            "INVALID_REQUEST",
            status.canonical_reason().unwrap_or("Invalid request"),
        )
        .into_response();
    }
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

async fn daemon_status(State(app): State<App>) -> Result<Json<Value>> {
    let available = app.blocking(|client| Ok(client.is_available())).await?;
    Ok(data(
        json!({"available": available, "read_only": app.read_only}),
    ))
}

async fn check(State(app): State<App>) -> Result<Json<Value>> {
    app.blocking(|client| {
        let Reply::Check(report) = containers::request(&client, None, Operation::Check)? else {
            return Err(Error::INTERNAL);
        };
        Ok(data(json!({
            "host": std::env::consts::OS,
            "required_namespaces_available": report.required_namespaces_available(),
            "capabilities": report.capabilities,
        })))
    })
    .await
}

fn router(app: App, webui: &WebUiConfig) -> Router {
    let endpoints = Router::new()
        .route("/health", get(async || data(json!({"status":"ok"}))))
        .route(
            "/version",
            get(async || data(json!({"version":env!("CARGO_PKG_VERSION")}))),
        )
        .route("/daemon/status", get(daemon_status))
        .route("/check", get(check))
        .nest("/configs", configs::routes())
        .route("/containers/{name}/services", post(services::run))
        .route("/containers/{name}/terminal", post(terminals::open))
        .route(
            "/terminals/{id}",
            post(terminals::input).delete(terminals::close),
        )
        .route("/containers", get(containers::list))
        .route("/containers/{name}", get(containers::info))
        .route("/containers/{name}/pid", get(containers::pid))
        .route("/containers/{name}/start", post(containers::start))
        .route("/containers/{name}/stop", post(containers::stop))
        .route("/containers/{name}/restart", post(containers::restart))
        .nest("/logs", logs::routes())
        .route("/containers/{name}/logs", get(logs::history))
        .route("/containers/{name}/logs/stream", get(logs::stream))
        .route("/stats", get(monitor::stats))
        .route("/stats/stream", get(monitor::stream))
        .route("/containers/{name}/stats", get(monitor::stats))
        .route("/containers/{name}/stats/stream", get(monitor::stream))
        .route("/events", get(monitor::events))
        .route("/files", post(files::upload))
        .route("/files/{id}", get(files::download).delete(files::delete))
        .route("/containers/{name}/install", post(tasks::install))
        .route("/containers/{name}/backup", post(tasks::backup))
        .route("/containers/{name}/export", post(tasks::export))
        .route("/containers/import/inspect", post(tasks::inspect))
        .route("/containers/import", post(tasks::import))
        .route("/tasks", get(tasks::list))
        .route("/tasks/{id}", get(tasks::detail))
        .route("/tasks/{id}/stream", get(tasks::stream));
    let frontend = webui::routes(webui, &app.home);
    Router::new()
        .nest("/api/v1", endpoints)
        .layer(DefaultBodyLimit::max(64 * 1024))
        .route_layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
        .merge(frontend)
}

struct LimitedListener(TcpListener, Arc<Semaphore>);

impl Listener for LimitedListener {
    type Addr = SocketAddr;
    type Io = InspectReader<TcpStream, Box<dyn FnMut(&[u8]) + Send>>;

    async fn accept(&mut self) -> (Self::Io, SocketAddr) {
        let permit = self
            .1
            .clone()
            .acquire_owned()
            .await
            .expect("connection pool is never closed");
        let (stream, address) = Listener::accept(&mut self.0).await;
        (
            InspectReader::new(
                stream,
                Box::new(move |_| {
                    let _keep_alive = &permit;
                }),
            ),
            address,
        )
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.0.local_addr()
    }
}

/// # Errors
/// Returns errors from local access checks, token loading, binding or serving HTTP.
pub fn serve(
    listen_override: Option<SocketAddr>,
    token_file_override: Option<&Path>,
    read_only: bool,
    max_connections: u16,
    mappings: Vec<(String, PathBuf)>,
) -> kurumidroid_error::Result<()> {
    let listen_config: ListenConfig = ConfigEntry::load_listen_home()?;
    let listen =
        listen_override.unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], listen_config.port)));
    ensure!(
        effective_uid() == 0 && listen.ip().is_loopback() && max_connections > 0,
        "API requires root, loopback and a positive connection limit"
    );
    let home = PathBuf::from(std::env::var_os("HOME").context("HOME is required")?);
    ensure!(home.is_absolute(), "HOME must be absolute");
    let token = match (token_file_override, listen_config.token) {
        (Some(path), _) => token_file_digest(path)?,
        (None, Some(token)) if !token.is_empty() => Sha256::digest(token).into(),
        (None, _) => token_file_digest(&kurumidroid_host::logs::api_token_path()?)?,
    };
    let app = Server::new(Client::for_parent(), token, read_only, mappings, home);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(async move {
        app.logs.listen(LogReceivers::receive(io::stdin())?)?;
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let listener = LimitedListener(
            TcpListener::bind(listen).await?,
            Arc::new(Semaphore::new(max_connections.into())),
        );
        tracing::info!(address = %listener.local_addr()?, "API listening");
        let shutdown = app.shutdown.clone();
        files::cleanup(app.clone());
        let mut stopping = shutdown.subscribe();
        let routes = router(app, &listen_config.webui);
        let server = axum::serve(listener, routes).with_graceful_shutdown(async move {
            let _ = stopping.wait_for(|done| *done).await;
        });
        let parent = tokio::task::spawn_blocking(|| io::stdin().read(&mut [0]));
        io::stdout().write_all(b"R")?;
        io::stdout().flush()?;
        let server = std::future::IntoFuture::into_future(server);
        tokio::pin!(server);
        tokio::select! {
            result = &mut server => return result.map_err(Into::into),
            _ = terminate.recv() => (),
            _ = interrupt.recv() => (),
            _ = parent => (),
        }
        shutdown.send_replace(true);
        let _ = tokio::time::timeout(Duration::from_secs(2), server).await;
        Ok(())
    });
    runtime.shutdown_timeout(Duration::from_secs(2));
    result
}
