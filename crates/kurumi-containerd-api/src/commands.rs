use std::{
    fs::File,
    os::{
        fd::{AsFd, BorrowedFd},
        unix::net::UnixStream,
    },
    time::Duration,
};

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use kurumi_containerd_daemon::{Client, CommandHandle, Operation, Request};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, unix::AsyncFd};

use crate::{App, Error, Result, containers, data, internal};

pub fn start(
    client: &Client,
    name: &str,
    operation: Operation,
    streams: [BorrowedFd<'_>; 3],
) -> Result<CommandHandle> {
    let selected = containers::entry(name)?;
    if !containers::running(client)?.contains_key(name) {
        return Err(Error::CONFLICT);
    }
    let config = selected.load_config().map_err(internal)?;
    client
        .start_command(
            &Request {
                config: Some(config),
                operation,
            },
            streams,
        )
        .map_err(internal)
}

pub async fn finish(command: CommandHandle) -> Result<i32> {
    // SAFETY: CommandHandle owns the same UnixStream until into_inner or drop.
    #[allow(unsafe_code)]
    let socket = unsafe { AsyncFd::register(command) }.map_err(internal)?;
    drop(socket.readable().await.map_err(internal)?);
    tokio::task::spawn_blocking(move || socket.into_inner().finish())
        .await
        .map_err(internal)?
        .map_err(internal)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    action: String,
    unit: Option<String>,
}

impl Service {
    fn command(self) -> Result<Operation> {
        let mut command = vec!["servicectl".to_owned(), self.action.clone()];
        match (self.action.as_str(), self.unit) {
            ("list", None) => (),
            ("status" | "start" | "stop" | "restart" | "enable" | "disable", Some(unit))
                if unit.len() <= 255
                    && unit
                        .as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_alphanumeric)
                    && unit
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._@:-".contains(&b)) =>
            {
                command.push(unit);
            }
            _ => return Err(Error::BAD),
        }
        if matches!(self.action.as_str(), "list" | "status") {
            command.push("--json".to_owned());
        }
        Ok(Operation::Run { command })
    }
}

pub async fn services(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(service): Json<Service>,
) -> Result<Json<Value>> {
    let operation = service.command()?;
    let permit = app
        .workers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error::BUSY)?;
    let client = app.client.clone();
    let (command, output) = tokio::task::spawn_blocking(move || {
        let input = File::open("/dev/null").map_err(internal)?;
        let (reader, writer) = UnixStream::pair().map_err(internal)?;
        reader.set_nonblocking(true).map_err(internal)?;
        let command = start(
            &client,
            &name,
            operation,
            [input.as_fd(), writer.as_fd(), writer.as_fd()],
        )?;
        Ok::<_, Error>((command, reader))
    })
    .await
    .map_err(internal)??;
    let output = tokio::net::UnixStream::from_std(output).map_err(internal)?;
    let capture = async {
        const LIMIT: usize = 256 * 1024;
        let mut bytes = Vec::new();
        output
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(internal)?;
        if bytes.len() > LIMIT {
            return Err(Error(
                StatusCode::BAD_GATEWAY,
                "OUTPUT_LIMIT",
                "Service output exceeds 256 KiB",
            ));
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    let result = tokio::time::timeout(Duration::from_secs(45), async {
        tokio::try_join!(finish(command), capture)
    })
    .await;
    drop(permit);
    let (status, output) = result.map_err(|_| Error::TIMEOUT)??;
    Ok(data(json!({"status":status, "output":output})))
}
