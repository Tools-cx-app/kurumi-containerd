// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    os::fd::AsFd,
    time::Duration,
};

use arc_swap::ArcSwap;
use axum::{
    Json,
    extract::{Path, State},
    response::Response,
};
use kurumi_containerd_abi::{
    process::is_io_error,
    terminal::{WindowSize, set_nonblocking, set_terminal_size},
};
use kurumi_containerd_daemon::Operation;
use kurumi_containerd_host::terminal::open_isolated_pty;
use serde::Deserialize;
use serde_json::Value;
use tokio::{
    io::{Interest, unix::AsyncFd},
    sync::mpsc,
    time::timeout,
};
use uuid::Uuid;

use crate::{App, Error, Result, commands, data, events, internal, try_rcu};

#[derive(Default)]
pub struct Terminals(ArcSwap<HashMap<Uuid, mpsc::Sender<Input>>>);

impl Terminals {
    fn remove(&self, id: Uuid) -> Result<()> {
        try_rcu(&self.0, |sessions| {
            sessions.remove(&id).ok_or(Error::MISSING)?;
            Ok(())
        })
    }
}

struct Session(App, Uuid);

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.0.terminals.remove(self.1);
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Size {
    rows: u16,
    columns: u16,
}

impl Size {
    fn window(&self) -> Result<WindowSize> {
        if !(1..=512).contains(&self.rows) || !(2..=1024).contains(&self.columns) {
            return Err(Error::BAD);
        }
        Ok(WindowSize {
            rows: self.rows,
            columns: self.columns,
            ..WindowSize::default()
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    Write(Vec<u8>),
    Resize(Size),
}

pub async fn open(
    State(app): State<App>,
    Path(name): Path<String>,
    Json(size): Json<Size>,
) -> Result<Response> {
    let window = size.window()?;
    let id = Uuid::new_v4();
    let (sender, receiver) = mpsc::channel(16);
    try_rcu(&app.terminals.0, move |sessions| {
        if sessions.len() >= 4 || sessions.contains_key(&id) {
            return Err(Error::BUSY);
        }
        sessions.insert(id, sender.clone());
        Ok(())
    })?;
    let session = Session(app.clone(), id);
    let (master, command) = app
        .blocking(move |client| {
            let pty = open_isolated_pty(Some(window)).map_err(internal)?;
            set_nonblocking(pty.master.as_fd()).map_err(internal)?;
            let login = Operation::Enter {
                user: "root".into(),
                shell: None,
            };
            let command = commands::start(&client, &name, login, [pty.slave.as_fd(); 3])?;
            Ok((File::from(pty.master), command))
        })
        .await?;
    // SAFETY: The owned PTY File stays inside AsyncFd until it is dropped.
    #[allow(unsafe_code)]
    let master = unsafe { AsyncFd::register(master) }.map_err(internal)?;
    Ok(events::subscribe(&app, move |events| async move {
        let _session = session;
        events.send("open", id, None).await?;
        let output = async {
            let (code, ()) = tokio::try_join!(commands::finish(command), read(&master, &events))?;
            Ok::<_, Error>(Some(code))
        };
        let status = tokio::select! {
            result = output => result?,
            result = write(&master, receiver) => {result?; None},
        };
        events.send("exit", status, None).await
    }))
}

async fn read(master: &AsyncFd<File>, events: &events::Sender) -> Result<()> {
    let mut bytes = [0; 4096];
    loop {
        match master
            .async_io(Interest::READABLE, |mut file| file.read(&mut bytes))
            .await
        {
            Ok(0) => return Ok(()),
            Err(error) if is_io_error(&error) => return Ok(()), // last slave closed
            Err(error) => return Err(internal(error)),
            Ok(n) => events.send("output", &bytes[..n], None).await?,
        }
    }
}

async fn write(master: &AsyncFd<File>, mut input: mpsc::Receiver<Input>) -> Result<()> {
    while let Ok(Some(message)) = timeout(Duration::from_mins(30), input.recv()).await {
        match message {
            Input::Resize(size) => {
                set_terminal_size(master.get_ref().as_fd(), &size.window()?).map_err(internal)?;
            }
            Input::Write(bytes) => {
                let mut rest = bytes.as_slice();
                while !rest.is_empty() {
                    let n = timeout(
                        Duration::from_secs(30),
                        master.async_io(Interest::WRITABLE, |mut file| file.write(rest)),
                    )
                    .await
                    .map_err(|_| Error::TIMEOUT)?
                    .map_err(internal)?;
                    if n == 0 {
                        return Err(Error::INTERNAL);
                    }
                    rest = &rest[n..];
                }
            }
        }
    }
    Ok(())
}

pub async fn input(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    Json(message): Json<Input>,
) -> Result<Json<Value>> {
    match &message {
        Input::Resize(size) => {
            size.window()?;
        }
        Input::Write(bytes) if !(1..=8192).contains(&bytes.len()) => return Err(Error::BAD),
        Input::Write(_) => (),
    }
    let sender = app
        .terminals
        .0
        .load()
        .get(&id)
        .cloned()
        .ok_or(Error::MISSING)?;
    timeout(Duration::from_secs(5), sender.send(message))
        .await
        .map_err(|_| Error::BUSY)?
        .map_err(|_| Error::MISSING)?;
    Ok(data(true))
}

pub async fn close(State(app): State<App>, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    app.terminals.remove(id)?;
    Ok(data(true))
}
