// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::rc::Rc;

use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use serde::{Deserialize, de::DeserializeOwned};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortController, Headers, RequestInit, RequestRedirect, Response};

#[derive(Clone)]
pub struct Client(Rc<str>);

#[derive(Deserialize)]
struct Data<T> {
    data: T,
}

#[derive(Deserialize)]
struct Failure {
    error: Code,
}

#[derive(Deserialize)]
pub struct Code {
    pub code: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Error(pub &'static str);

pub type Result<T> = std::result::Result<T, Error>;

impl From<JsValue> for Error {
    fn from(_: JsValue) -> Self {
        Self("network")
    }
}

impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self("invalid")
    }
}

impl Code {
    pub fn error(&self) -> Error {
        Error(match self.code.as_str() {
            "UNAUTHORIZED" => "unauthorized",
            "READ_ONLY" => "read-only",
            "FOREGROUND_REQUIRED" => "foreground",
            "CONFLICT" => "conflict",
            "TIMEOUT" => "timeout",
            "DAEMON_UNAVAILABLE" => "offline",
            "NOT_FOUND" | "CONTAINER_NOT_FOUND" => "missing",
            "BUSY" => "busy",
            "CANCELLED" => "cancelled",
            "NETWORK" => "network",
            "BAD_REQUEST" => "bad-request",
            "INVALID_SERVICE_LIST" => "invalid-service-list",
            "FILE_TOO_LARGE" => "too-large",
            _ => "failed",
        })
    }
}

// Keep the controller alive until the body, including an SSE reader, is dropped.
pub struct Request(AbortController);

impl Drop for Request {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn timed<T>(future: impl Future<Output = Result<T>>) -> Result<T> {
    match select(std::pin::pin!(future), TimeoutFuture::new(65_000)).await {
        Either::Left((result, _)) => result,
        Either::Right(_) => Err(Error("timeout")),
    }
}

async fn body(response: &Response) -> Result<String> {
    JsFuture::from(response.text()?)
        .await?
        .as_string()
        .ok_or(Error("invalid"))
}

impl Client {
    pub fn new(token: &str) -> Self {
        Self(format!("Bearer {token}").into())
    }

    pub async fn request(
        &self,
        method: &str,
        path: &str,
        cursor: Option<&str>,
    ) -> Result<(Request, Response)> {
        self.send(method, path, cursor, None).await
    }

    pub fn authorization(&self) -> &str {
        &self.0
    }

    pub(super) async fn send(
        &self,
        method: &str,
        path: &str,
        cursor: Option<&str>,
        input: Option<&str>,
    ) -> Result<(Request, Response)> {
        let request = Request(AbortController::new()?);
        let headers = Headers::new()?;
        headers.set("Authorization", &self.0)?;
        if let Some(id) = cursor {
            headers.set("Last-Event-ID", id)?;
        }
        let options = RequestInit::new();
        if let Some(value) = input {
            headers.set("Content-Type", "application/json")?;
            options.set_body(&JsValue::from_str(value));
        }
        options.set_headers_headers(&headers);
        options.set_method(method);
        options.set_redirect(RequestRedirect::Error);
        options.set_signal(Some(&request.0.signal()));
        let url = format!("/api/v1/{path}");
        let fetch = web_sys::window()
            .unwrap()
            .fetch_with_str_and_init(&url, &options);
        timed(async {
            let response = JsFuture::from(fetch).await?.dyn_into::<Response>()?;
            if response.status() == 401 {
                return Err(Error("unauthorized"));
            }
            if !response.ok() {
                let failure: Failure = serde_json::from_str(&body(&response).await?)?;
                return Err(failure.error.error());
            }
            Ok((request, response))
        })
        .await
    }

    pub(super) async fn json<T>(&self, method: &str, path: &str, input: Option<&str>) -> Result<T>
    where
        T: DeserializeOwned,
    {
        let (_request, response) = self.send(method, path, None, input).await?;
        let text = timed(body(&response)).await?;
        Ok(serde_json::from_str::<Data<T>>(&text)?.data)
    }

    pub async fn get<T>(&self, path: &str) -> Result<T>
    where
        T: DeserializeOwned,
    {
        self.json("GET", path, None).await
    }

    pub async fn post<T>(&self, path: &str, input: &serde_json::Value) -> Result<T>
    where
        T: DeserializeOwned,
    {
        self.json("POST", path, Some(&input.to_string())).await
    }
}
