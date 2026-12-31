// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use js_sys::Array;
use serde_json::{Value, json};
use tessera_ui::spawn_local;
use wasm_bindgen::prelude::*;
use web_sys::{AbortController, AbortSignal, Response};

use super::client::{Client, Code, Error, Result};
use super::{App, open, report};
use crate::state::{Page, Task};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = kurumidroid, catch)]
    async fn choose(
        operation: &str,
        target: &str,
        manifest: &str,
        signal: &AbortSignal,
    ) -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = kurumidroid, catch)]
    async fn upload(
        file: JsValue,
        authorization: &str,
        signal: &AbortSignal,
    ) -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = kurumidroid, catch)]
    async fn save(
        response: Response,
        name: &str,
        signal: &AbortSignal,
    ) -> std::result::Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = kurumidroid)]
    fn finish();
}

struct Dialog(AbortController);

impl Drop for Dialog {
    fn drop(&mut self) {
        self.0.abort();
        finish();
    }
}

fn file_error(error: Error) -> Error {
    if error == Error("missing") {
        Error("expired")
    } else {
        error
    }
}

fn browser_error(value: JsValue) -> Error {
    Code {
        code: value.as_string().unwrap_or_default(),
    }
    .error()
}

async fn fields(
    operation: &str,
    target: &str,
    manifest: &str,
    signal: &AbortSignal,
) -> Result<(String, Value, JsValue)> {
    let input = choose(operation, target, manifest, signal)
        .await
        .map_err(browser_error)?;
    if input.is_null() {
        return Err(Error("cancelled"));
    }
    let input = Array::from(&input);
    let name = input.get(0).as_string().ok_or(Error("invalid"))?;
    let body = serde_json::from_str(&input.get(1).as_string().ok_or(Error("invalid"))?)?;
    Ok((name, body, input.get(2)))
}

async fn submit(
    app: App,
    client: &Client,
    operation: &str,
    target: &str,
    signal: &AbortSignal,
) -> Result<Task> {
    let (mut name, mut body, file) = fields(operation, target, "", signal).await?;
    if file.is_undefined() {
        return client
            .post(&format!("containers/{name}/{operation}"), &body)
            .await;
    }
    let id = upload(file, client.authorization(), signal)
        .await
        .map_err(browser_error)?
        .as_string()
        .ok_or(Error("invalid"))?;
    let result = async {
        let path = if operation == "import" {
            let manifest: Value = client
                .post("containers/import/inspect", &json!({"file_id":id}))
                .await?;
            (name, body, _) = fields(operation, target, &manifest.to_string(), signal).await?;
            "containers/import".to_owned()
        } else {
            format!("containers/{name}/install")
        };
        if app.with(|s| s.store).with(|s| {
            s.busy.contains(&name)
                || s.containers
                    .iter()
                    .flatten()
                    .any(|item| item.name == name && item.active)
        }) {
            return Err(Error("conflict"));
        }
        body["file_id"] = json!(id);
        client.post(&path, &body).await
    }
    .await;
    // Accepted jobs hold their own reference to the archive. Release our upload slot.
    if !matches!(result, Err(Error("unauthorized"))) {
        let removal = client.request("DELETE", &format!("files/{id}"), None).await;
        if let Err(error @ Error("unauthorized" | "read-only")) = removal {
            return Err(error);
        }
    }
    result.map_err(file_error)
}

async fn download(client: &Client, file: &str, name: &str, signal: &AbortSignal) -> Result<()> {
    let (_request, response) = client
        .request("GET", &format!("files/{file}"), None)
        .await
        .map_err(file_error)?;
    let disposition = response
        .headers()
        .get("Content-Disposition")?
        .unwrap_or_default();
    let extension = disposition
        .trim_end_matches('"')
        .rsplit('.')
        .next()
        .unwrap_or_default();
    let extension = match extension {
        "zst" | "xz" | "tar" | "zip" | "kurumidroid" => extension,
        _ => "archive",
    };
    save(response, &format!("{name}.{extension}"), signal)
        .await
        .map_err(browser_error)?;
    Ok(())
}

pub fn run(app: App, operation: &'static str, target: String, file: Option<String>) {
    app.with_mut(|s| {
        let Some(client) = s.client.clone() else {
            return;
        };
        let store = s.store;
        if store.with(|s| s.transferring || (operation != "download" && !s.writable(&target))) {
            return;
        }
        store.with_mut(|s| {
            s.transferring = true;
            s.notice = None;
        });
        s.operations.retain(|task| !task.is_finished());
        s.operations.push(spawn_local(async move {
            let result = async {
                let dialog = Dialog(AbortController::new()?);
                let signal = dialog.0.signal();
                if let Some(id) = file {
                    if operation == "download" {
                        download(&client, &id, &target, &signal).await?;
                    } else {
                        client
                            .request("DELETE", &format!("files/{id}"), None)
                            .await
                            .map_err(file_error)?;
                        store.with_mut(|s| s.removed.push(id));
                    }
                    return Ok(None);
                }
                submit(app, &client, operation, &target, &signal)
                    .await
                    .map(Some)
            }
            .await;
            store.with_mut(|s| s.transferring = false);
            match result {
                Ok(Some(task)) => open(app, Page::Task(task.id)),
                Ok(None) | Err(Error("cancelled")) => {}
                Err(error) => {
                    if matches!(error.0, "timeout" | "conflict") {
                        open(app, Page::Tasks);
                    }
                    report(app, error);
                }
            }
        }));
    });
}
