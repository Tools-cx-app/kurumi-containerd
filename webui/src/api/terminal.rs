// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use futures_util::{
    StreamExt as _,
    future::{Either, select},
};
use js_sys::Uint8Array;
use tessera_ui::spawn_local;
use wasm_bindgen::prelude::*;
use web_sys::{AbortController, AbortSignal};

use super::{
    App,
    client::{Client, Code, Error, Result},
    report,
};
use crate::components::tr;

#[wasm_bindgen]
extern "C" {
    type Terminal;
    #[wasm_bindgen(js_namespace = kurumidroid, js_name = openTerminal, catch)]
    async fn open_terminal(
        name: &str,
        close: &str,
        signal: &AbortSignal,
    ) -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(method)]
    fn size(this: &Terminal) -> String;
    #[wasm_bindgen(method, js_name = nextInput)]
    async fn next_input(this: &Terminal) -> JsValue;
    #[wasm_bindgen(method)]
    async fn output(this: &Terminal, bytes: Uint8Array);
    #[wasm_bindgen(method)]
    fn exited(this: &Terminal, message: &str);
    #[wasm_bindgen(method)]
    async fn closed(this: &Terminal) -> JsValue;
}

struct Dialog(AbortController);
impl Drop for Dialog {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn input(client: &Client, terminal: &Terminal, path: &str) -> Result<()> {
    loop {
        let message = terminal
            .next_input()
            .await
            .as_string()
            .ok_or(Error("invalid"))?;
        let _: bool = client.json("POST", path, Some(&message)).await?;
    }
}

async fn connect(client: &Client, name: &str, terminal: &Terminal) -> Result<()> {
    let path = format!("containers/{name}/terminal");
    let size = terminal.size();
    let (_request, response) = client.send("POST", &path, None, Some(&size)).await?;
    let mut events = super::sse::events(response)?;
    let open = events.next().await.ok_or(Error("network"))??;
    if open.event != "open" {
        return Err(Error("failed"));
    }
    let id: String = serde_json::from_str(&open.data)?;
    let path = format!("terminals/{id}");
    let output = async {
        while let Some(event) = events.next().await {
            let event = event?;
            match event.event.as_str() {
                "output" => {
                    let bytes = js_sys::JSON::parse(&event.data)?;
                    terminal.output(Uint8Array::new(&bytes)).await;
                }
                "exit" => {
                    let code: Option<i32> = serde_json::from_str(&event.data)?;
                    let message = code.map_or_else(
                        || tr("disconnected"),
                        |code| format!("{} {code}", tr("exit-code")),
                    );
                    terminal.exited(&message);
                    return Ok(());
                }
                "error" => return Err(serde_json::from_str::<Code>(&event.data)?.error()),
                _ => (),
            }
        }
        Err(Error("network"))
    };
    match select(
        std::pin::pin!(output),
        std::pin::pin!(input(client, terminal, &path)),
    )
    .await
    {
        Either::Left((result, _)) | Either::Right((result, _)) => result,
    }
}

async fn run(client: Client, name: String) -> Result<()> {
    let dialog = Dialog(AbortController::new()?);
    let terminal: Terminal = open_terminal(&name, &tr("close"), &dialog.0.signal())
        .await?
        .unchecked_into();
    let session = async {
        connect(&client, &name, &terminal).await?;
        // Keep the final output visible until the user dismisses the dialog.
        std::future::pending::<Result<()>>().await
    };
    match select(std::pin::pin!(terminal.closed()), std::pin::pin!(session)).await {
        Either::Left((reason, _)) if reason == "overflow" => Err(Error("busy")),
        Either::Left(_) => Ok(()),
        Either::Right((result, _)) => result,
    }
}

pub fn open(app: App, name: String) {
    app.with_mut(|session| {
        if let Some(client) = session.client.clone()
            && session.store.with(|s| s.writable(&name))
        {
            session.terminal = Some(spawn_local(async move {
                if let Err(error) = run(client, name).await {
                    report(app, error);
                }
            }));
        }
    });
}
