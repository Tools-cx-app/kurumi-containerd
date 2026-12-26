// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::convert::Infallible;

use axum::response::{
    IntoResponse, Response, Sse,
    sse::{Event, KeepAlive},
};
use futures_util::stream;
use serde_json::json;
use tokio::sync::mpsc;

use crate::{App, Error, Result};

pub struct Sender(mpsc::Sender<Event>);

impl Sender {
    pub async fn send(
        &self,
        kind: &str,
        data: impl serde::Serialize,
        id: Option<String>,
    ) -> Result<()> {
        let event = Event::default()
            .event(kind)
            .json_data(data)
            .map_err(|_| Error::INTERNAL)?;
        let event = if let Some(id) = id {
            event.id(id)
        } else {
            event
        };
        self.0.send(event).await.map_err(|_| Error::INTERNAL)
    }
}

pub fn subscribe<F>(app: &App, produce: impl FnOnce(Sender) -> F) -> Response
where
    F: Future<Output = Result<()>> + Send + 'static,
{
    let mut shutdown = app.shutdown.subscribe();
    let (sender, receiver) = mpsc::channel(16);
    let producer = produce(Sender(sender.clone()));
    tokio::spawn(async move {
        tokio::select! {
            _ = shutdown.wait_for(|done| *done) => (),
            () = sender.closed() => (),
            result = producer => {
                if let Err(error) = result {
                    let _ = sender.try_send(Event::default().event("error").data(json!({"code":error.1}).to_string()));
                }
            }
        }
    });
    let stream = stream::unfold(receiver, |mut receiver| async move {
        receiver
            .recv()
            .await
            .map(|event| (Ok::<_, Infallible>(event), receiver))
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}
