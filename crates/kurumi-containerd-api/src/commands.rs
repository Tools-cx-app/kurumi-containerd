// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    fs::File,
    os::{
        fd::{AsFd, BorrowedFd},
        unix::net::UnixStream,
    },
    time::Duration,
};

use axum::http::StatusCode;
use kurumi_containerd_daemon::{Client, CommandHandle, Operation, Request};
use serde::Serialize;
use tokio::io::{AsyncReadExt as _, unix::AsyncFd};

use crate::{App, Error, Result, containers, internal};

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

#[derive(Serialize)]
pub struct Output {
    pub status: i32,
    pub output: String,
}

pub async fn capture(app: &App, name: &str, args: &[&str]) -> Result<Output> {
    let name = name.to_owned();
    let operation = Operation::Run {
        command: args.iter().map(|arg| (*arg).to_owned()).collect(),
    };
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
    Ok(Output { status, output })
}
