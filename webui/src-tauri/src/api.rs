// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use futures_util::StreamExt as _;
use reqwest::{
    Client, Method, Response,
    header::{AUTHORIZATION, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE, HeaderValue},
    redirect::Policy,
};
use serde::Serialize;
use tauri::{AppHandle, Manager as _, State, ipc::Channel};
use tokio::{
    fs::File,
    io::AsyncWriteExt as _,
    sync::{mpsc, oneshot, watch},
};
use url::{Host, Url};
use uuid::Uuid;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(65);
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(3600);
const MAX_DOWNLOAD_BYTES: u64 = 8 * 1024 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub(crate) struct ApiResponse {
    pub(crate) status: u16,
    pub(crate) body: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct ApiBridgeError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl ApiBridgeError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn from_reqwest(error: &reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::new("TIMEOUT", error.to_string())
        } else {
            Self::new("NETWORK", error.to_string())
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum SseMessage {
    Event {
        event: String,
        data: String,
        id: Option<String>,
    },
    Closed {
        code: Option<&'static str>,
    },
}

#[derive(Clone, Serialize)]
pub(crate) struct DownloadProgress {
    pub(crate) downloaded: u64,
    pub(crate) total: Option<u64>,
}

#[derive(Debug, Serialize)]
pub(crate) struct DownloadResult {
    pub(crate) filename: String,
    pub(crate) saved_path: String,
    pub(crate) bytes: u64,
}

struct UploadEntry {
    chunks: Option<mpsc::Sender<Result<Vec<u8>, io::Error>>>,
    done: oneshot::Receiver<Result<ApiResponse, ApiBridgeError>>,
    cancel: watch::Sender<bool>,
}

pub(crate) struct ApiState {
    loopback: Client,
    remote: Client,
    streams: Mutex<HashMap<String, watch::Sender<bool>>>,
    uploads: Mutex<HashMap<String, UploadEntry>>,
    downloads: Mutex<HashMap<String, watch::Sender<bool>>>,
}

impl Default for ApiState {
    fn default() -> Self {
        Self::new()
    }
}

impl ApiState {
    #[must_use]
    pub(crate) fn new() -> Self {
        let builder = || {
            Client::builder()
                .user_agent(concat!("kurumidroid-webui/", env!("CARGO_PKG_VERSION")))
                .redirect(Policy::none())
                .connect_timeout(Duration::from_secs(10))
        };
        let loopback = builder()
            .no_proxy()
            .build()
            .expect("failed to build loopback HTTP client");
        let remote = builder()
            .build()
            .expect("failed to build remote HTTP client");
        Self {
            loopback,
            remote,
            streams: Mutex::new(HashMap::new()),
            uploads: Mutex::new(HashMap::new()),
            downloads: Mutex::new(HashMap::new()),
        }
    }

    fn client(&self, is_loopback: bool) -> Client {
        if is_loopback {
            self.loopback.clone()
        } else {
            self.remote.clone()
        }
    }
}

fn lock_map<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

async fn wait_cancelled(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            if *rx.borrow_and_update() {
                return;
            }
            std::future::pending::<()>().await;
        }
    }
}

fn build_endpoint(base_url: &str, path: &str) -> Result<(Url, bool), ApiBridgeError> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let mut url = Url::parse(trimmed)
        .map_err(|_| ApiBridgeError::new("BAD_REQUEST", "Invalid server URL"))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(ApiBridgeError::new(
            "BAD_REQUEST",
            "Server URL must use HTTP or HTTPS without credentials",
        ));
    }
    let is_loopback = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    };
    let (raw_path, query) = path
        .split_once('?')
        .map_or((path, None), |(p, q)| (p, Some(q)));
    let clean = raw_path.trim_start_matches('/');
    if clean.contains('\r')
        || clean.contains('\n')
        || clean.split('/').any(|part| matches!(part, "." | ".."))
    {
        return Err(ApiBridgeError::new("BAD_REQUEST", "Invalid API path"));
    }
    let base_path = url.path().trim_end_matches('/');
    let full_path = if clean.is_empty() {
        format!("{base_path}/api/v1")
    } else {
        format!("{base_path}/api/v1/{clean}")
    };
    url.set_path(&full_path);
    url.set_query(query);
    Ok((url, is_loopback))
}

fn bearer(token: &str) -> Result<HeaderValue, ApiBridgeError> {
    HeaderValue::from_str(&format!("Bearer {token}"))
        .map_err(|_| ApiBridgeError::new("UNAUTHORIZED", "Invalid API token"))
}

fn parse_method(method: &str) -> Result<Method, ApiBridgeError> {
    match method {
        "GET" => Ok(Method::GET),
        "POST" => Ok(Method::POST),
        "PUT" => Ok(Method::PUT),
        "DELETE" => Ok(Method::DELETE),
        "HEAD" => Ok(Method::HEAD),
        _ => Err(ApiBridgeError::new(
            "BAD_REQUEST",
            "Unsupported HTTP method",
        )),
    }
}

fn decode_base64(input: &str) -> Result<Vec<u8>, ApiBridgeError> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err(ApiBridgeError::new("BAD_REQUEST", "Invalid base64 length"));
    }
    let mut output = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks_exact(4) {
        let mut vals = [0_u8; 4];
        let mut pad = 0_usize;
        for (idx, &byte) in chunk.iter().enumerate() {
            vals[idx] = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if idx >= 2 => {
                    pad += 1;
                    0
                }
                _ => {
                    return Err(ApiBridgeError::new(
                        "BAD_REQUEST",
                        "Invalid base64 character",
                    ));
                }
            };
        }
        output.push((vals[0] << 2) | (vals[1] >> 4));
        if pad < 2 {
            output.push((vals[1] << 4) | (vals[2] >> 2));
        }
        if pad == 0 {
            output.push((vals[2] << 6) | vals[3]);
        }
    }
    Ok(output)
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub(crate) async fn api_request(
    state: State<'_, ApiState>,
    base_url: String,
    token: String,
    method: String,
    path: String,
    body: Option<String>,
) -> Result<ApiResponse, ApiBridgeError> {
    let (url, is_loopback) = build_endpoint(&base_url, &path)?;
    let method = parse_method(&method)?;
    let auth = bearer(&token)?;
    let mut request = state
        .client(is_loopback)
        .request(method, url)
        .header(AUTHORIZATION, auth)
        .timeout(REQUEST_TIMEOUT);
    if let Some(payload) = body {
        request = request
            .header(CONTENT_TYPE, "application/json")
            .body(payload);
    }
    let response = request
        .send()
        .await
        .map_err(|error| ApiBridgeError::from_reqwest(&error))?;
    let status = response.status().as_u16();
    let text = tokio::time::timeout(REQUEST_TIMEOUT, response.text())
        .await
        .map_err(|_| ApiBridgeError::new("TIMEOUT", "Response body timed out"))?
        .map_err(|error| ApiBridgeError::from_reqwest(&error))?;
    Ok(ApiResponse { status, body: text })
}

struct SseParser {
    line: Vec<u8>,
    skip_lf: bool,
    event_type: Option<String>,
    data_lines: Vec<String>,
    last_id: Option<String>,
}

impl SseParser {
    fn new() -> Self {
        Self {
            line: Vec::new(),
            skip_lf: false,
            event_type: None,
            data_lines: Vec::new(),
            last_id: None,
        }
    }

    fn feed(&mut self, bytes: &[u8]) -> Vec<SseMessage> {
        let mut events = Vec::new();
        for &byte in bytes {
            if self.skip_lf {
                self.skip_lf = false;
                if byte == b'\n' {
                    continue;
                }
            }
            if byte == b'\r' {
                self.skip_lf = true;
                if let Some(msg) = self.process_line() {
                    events.push(msg);
                }
            } else if byte == b'\n' {
                if let Some(msg) = self.process_line() {
                    events.push(msg);
                }
            } else {
                self.line.push(byte);
            }
        }
        events
    }

    fn process_line(&mut self) -> Option<SseMessage> {
        let raw = String::from_utf8_lossy(&self.line).into_owned();
        self.line.clear();
        if raw.is_empty() {
            if self.data_lines.is_empty() {
                self.event_type = None;
                return None;
            }
            let event = self
                .event_type
                .take()
                .unwrap_or_else(|| "message".to_owned());
            let data = self.data_lines.join("\n");
            self.data_lines.clear();
            return Some(SseMessage::Event {
                event,
                data,
                id: self.last_id.clone(),
            });
        }
        if raw.starts_with(':') {
            return None;
        }
        let (field, value) = raw
            .split_once(':')
            .map_or((raw.as_str(), ""), |(field, rest)| {
                (field, rest.strip_prefix(' ').unwrap_or(rest))
            });
        match field {
            "event" => self.event_type = Some(value.to_owned()),
            "data" => self.data_lines.push(value.to_owned()),
            "id" if !value.contains('\0') => self.last_id = Some(value.to_owned()),
            _ => (),
        }
        None
    }
}

#[allow(clippy::needless_pass_by_value)]
async fn pump_sse_stream(
    app: AppHandle,
    stream_id: String,
    response: Response,
    mut cancel_rx: watch::Receiver<bool>,
    on_event: Channel<SseMessage>,
) {
    let mut parser = SseParser::new();
    let mut body_stream = response.bytes_stream();
    let mut close_code: Option<&'static str> = None;
    loop {
        tokio::select! {
            () = wait_cancelled(&mut cancel_rx) => {
                close_code = Some("CANCELLED");
                break;
            }
            chunk = body_stream.next() => {
                match chunk {
                    Some(Ok(bytes)) => {
                        for event in parser.feed(&bytes) {
                            if on_event.send(event).is_err() {
                                close_code = Some("CANCELLED");
                                break;
                            }
                        }
                        if close_code.is_some() {
                            break;
                        }
                    }
                    Some(Err(_)) => {
                        close_code = Some("NETWORK");
                        break;
                    }
                    None => break,
                }
            }
        }
    }
    let state = app.state::<ApiState>();
    lock_map(&state.streams).remove(&stream_id);
    let _ = on_event.send(SseMessage::Closed { code: close_code });
}

#[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
#[tauri::command]
pub(crate) async fn api_sse_open(
    app: AppHandle,
    state: State<'_, ApiState>,
    id: String,
    base_url: String,
    token: String,
    method: String,
    path: String,
    body: Option<String>,
    last_event_id: Option<String>,
    on_event: Channel<SseMessage>,
) -> Result<ApiResponse, ApiBridgeError> {
    let (url, is_loopback) = build_endpoint(&base_url, &path)?;
    let method = parse_method(&method)?;
    let auth = bearer(&token)?;
    let mut request = state
        .client(is_loopback)
        .request(method, url)
        .header(AUTHORIZATION, auth);
    if let Some(cursor) = last_event_id {
        let header = HeaderValue::from_str(&cursor)
            .map_err(|_| ApiBridgeError::new("BAD_REQUEST", "Invalid Last-Event-ID"))?;
        request = request.header("Last-Event-ID", header);
    }
    if let Some(payload) = body {
        request = request
            .header(CONTENT_TYPE, "application/json")
            .body(payload);
    }
    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    {
        let mut streams = lock_map(&state.streams);
        if let Some(previous) = streams.insert(id.clone(), cancel_tx) {
            let _ = previous.send(true);
        }
    }

    let send_future = tokio::time::timeout(REQUEST_TIMEOUT, request.send());
    let response = tokio::select! {
        () = wait_cancelled(&mut cancel_rx) => {
            lock_map(&state.streams).remove(&id);
            return Err(ApiBridgeError::new("CANCELLED", "Stream cancelled"));
        }
        result = send_future => {
            match result {
                Ok(Ok(response)) => response,
                Ok(Err(error)) => {
                    lock_map(&state.streams).remove(&id);
                    return Err(ApiBridgeError::from_reqwest(&error));
                }
                Err(_) => {
                    lock_map(&state.streams).remove(&id);
                    return Err(ApiBridgeError::new("TIMEOUT", "Stream connection timed out"));
                }
            }
        }
    };

    let status = response.status().as_u16();
    if !response.status().is_success() {
        lock_map(&state.streams).remove(&id);
        let text = tokio::time::timeout(REQUEST_TIMEOUT, response.text())
            .await
            .map_err(|_| ApiBridgeError::new("TIMEOUT", "Error response timed out"))?
            .map_err(|error| ApiBridgeError::from_reqwest(&error))?;
        return Ok(ApiResponse { status, body: text });
    }

    tauri::async_runtime::spawn(pump_sse_stream(app, id, response, cancel_rx, on_event));
    Ok(ApiResponse {
        status,
        body: String::new(),
    })
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub(crate) fn api_sse_close(state: State<'_, ApiState>, id: &str) {
    if let Some(cancel) = lock_map(&state.streams).remove(id) {
        let _ = cancel.send(true);
    }
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub(crate) fn api_upload_start(
    state: State<'_, ApiState>,
    base_url: &str,
    token: &str,
    content_length: Option<u64>,
) -> Result<String, ApiBridgeError> {
    let (url, is_loopback) = build_endpoint(base_url, "files")?;
    let auth = bearer(token)?;
    let (chunk_tx, mut chunk_rx) = mpsc::channel::<Result<Vec<u8>, io::Error>>(4);
    let (done_tx, done_rx) = oneshot::channel();
    let (cancel_tx, mut cancel_rx) = watch::channel(false);

    let stream = futures_util::stream::poll_fn(move |cx| chunk_rx.poll_recv(cx));
    let mut request = state
        .client(is_loopback)
        .post(url)
        .header(AUTHORIZATION, auth)
        .timeout(TRANSFER_TIMEOUT)
        .body(reqwest::Body::wrap_stream(stream));
    if let Some(length) = content_length {
        request = request.header(CONTENT_LENGTH, length);
    }

    tauri::async_runtime::spawn(async move {
        let result = tokio::select! {
            () = wait_cancelled(&mut cancel_rx) => {
                Err(ApiBridgeError::new("CANCELLED", "Upload cancelled"))
            }
            response = request.send() => {
                match response {
                    Ok(response) => {
                        let status = response.status().as_u16();
                        match response.text().await {
                            Ok(body) => Ok(ApiResponse { status, body }),
                            Err(error) => Err(ApiBridgeError::from_reqwest(&error)),
                        }
                    }
                    Err(error) => Err(ApiBridgeError::from_reqwest(&error)),
                }
            }
        };
        let _ = done_tx.send(result);
    });

    let upload_id = Uuid::new_v4().to_string();
    lock_map(&state.uploads).insert(
        upload_id.clone(),
        UploadEntry {
            chunks: Some(chunk_tx),
            done: done_rx,
            cancel: cancel_tx,
        },
    );
    Ok(upload_id)
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub(crate) async fn api_upload_chunk(
    state: State<'_, ApiState>,
    upload_id: String,
    data_base64: String,
) -> Result<(), ApiBridgeError> {
    let bytes = decode_base64(&data_base64)?;
    let sender = {
        let uploads = lock_map(&state.uploads);
        uploads
            .get(&upload_id)
            .and_then(|entry| entry.chunks.clone())
            .ok_or_else(|| ApiBridgeError::new("CANCELLED", "Upload session closed"))?
    };
    sender
        .send(Ok(bytes))
        .await
        .map_err(|_| ApiBridgeError::new("NETWORK", "Upload stream closed unexpectedly"))
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub(crate) async fn api_upload_finish(
    state: State<'_, ApiState>,
    upload_id: String,
) -> Result<ApiResponse, ApiBridgeError> {
    let (_cancel, done) = {
        let mut uploads = lock_map(&state.uploads);
        let mut entry = uploads
            .remove(&upload_id)
            .ok_or_else(|| ApiBridgeError::new("CANCELLED", "Upload not found"))?;
        entry.chunks.take();
        (entry.cancel, entry.done)
    };
    done.await
        .map_err(|_| ApiBridgeError::new("NETWORK", "Upload worker dropped"))?
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub(crate) fn api_upload_cancel(state: State<'_, ApiState>, upload_id: &str) {
    if let Some(mut entry) = lock_map(&state.uploads).remove(upload_id) {
        entry.chunks.take();
        let _ = entry.cancel.send(true);
    }
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
        .collect();
    if cleaned.is_empty() || matches!(cleaned.as_str(), "." | "..") {
        "kurumidroid".to_owned()
    } else {
        cleaned
    }
}

fn unique_path(directory: &Path, stem: &str, extension: &str) -> (String, PathBuf) {
    let candidate = format!("{stem}.{extension}");
    let path = directory.join(&candidate);
    if !path.exists() {
        return (candidate, path);
    }
    for index in 1..10_000 {
        let candidate = format!("{stem}-{index}.{extension}");
        let path = directory.join(&candidate);
        if !path.exists() {
            return (candidate, path);
        }
    }
    let candidate = format!("{stem}-{}.{extension}", Uuid::new_v4());
    let path = directory.join(&candidate);
    (candidate, path)
}

async fn write_download_stream(
    destination: &Path,
    response: Response,
    total: Option<u64>,
    mut cancel_rx: watch::Receiver<bool>,
    on_progress: &Channel<DownloadProgress>,
) -> Result<u64, ApiBridgeError> {
    let mut file = File::create(destination)
        .await
        .map_err(|error| ApiBridgeError::new("FAILED", error.to_string()))?;
    let mut downloaded = 0_u64;
    let mut body_stream = response.bytes_stream();
    let result = loop {
        tokio::select! {
            () = wait_cancelled(&mut cancel_rx) => {
                break Err(ApiBridgeError::new("CANCELLED", "Download cancelled"));
            }
            chunk = body_stream.next() => {
                match chunk {
                    Some(Ok(bytes)) => {
                        downloaded = downloaded.saturating_add(bytes.len() as u64);
                        if downloaded > MAX_DOWNLOAD_BYTES {
                            break Err(ApiBridgeError::new("FILE_TOO_LARGE", "Archive exceeds 8 GiB"));
                        }
                        if let Err(error) = file.write_all(&bytes).await {
                            break Err(ApiBridgeError::new("FAILED", error.to_string()));
                        }
                        let _ = on_progress.send(DownloadProgress { downloaded, total });
                    }
                    Some(Err(error)) => {
                        break Err(ApiBridgeError::from_reqwest(&error));
                    }
                    None => break Ok(()),
                }
            }
        }
    };
    if let Err(error) = result {
        drop(file);
        let _ = tokio::fs::remove_file(destination).await;
        return Err(error);
    }
    file.flush()
        .await
        .map_err(|error| ApiBridgeError::new("FAILED", error.to_string()))?;
    Ok(downloaded)
}

#[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
#[tauri::command]
pub(crate) async fn api_download_save(
    app: AppHandle,
    state: State<'_, ApiState>,
    download_id: String,
    base_url: String,
    token: String,
    file_id: String,
    container_name: String,
    on_progress: Channel<DownloadProgress>,
) -> Result<DownloadResult, ApiBridgeError> {
    let (url, is_loopback) = build_endpoint(&base_url, &format!("files/{file_id}"))?;
    let auth = bearer(&token)?;
    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    lock_map(&state.downloads).insert(download_id.clone(), cancel_tx);

    let request = state
        .client(is_loopback)
        .get(url)
        .header(AUTHORIZATION, auth)
        .timeout(TRANSFER_TIMEOUT);

    let response = tokio::select! {
        () = wait_cancelled(&mut cancel_rx) => {
            lock_map(&state.downloads).remove(&download_id);
            return Err(ApiBridgeError::new("CANCELLED", "Download cancelled"));
        }
        result = request.send() => {
            match result {
                Ok(response) => response,
                Err(error) => {
                    lock_map(&state.downloads).remove(&download_id);
                    return Err(ApiBridgeError::from_reqwest(&error));
                }
            }
        }
    };

    if !response.status().is_success() {
        lock_map(&state.downloads).remove(&download_id);
        let status = response.status().as_u16();
        let code = match status {
            401 => "UNAUTHORIZED",
            404 => "NOT_FOUND",
            403 => "READ_ONLY",
            _ => "FAILED",
        };
        return Err(ApiBridgeError::new(
            code,
            format!("Download failed with HTTP {status}"),
        ));
    }

    let extension = response
        .headers()
        .get(CONTENT_DISPOSITION)
        .and_then(|value| value.to_str().ok())
        .and_then(|disposition| disposition.trim_end_matches('"').rsplit('.').next())
        .filter(|ext| matches!(*ext, "zst" | "xz" | "tar" | "zip" | "kurumidroid"))
        .unwrap_or("archive")
        .to_owned();
    let total = response.content_length();
    let stem = sanitize_filename(&container_name);

    let directory = app
        .path()
        .download_dir()
        .or_else(|_| app.path().app_data_dir())
        .map_err(|error| ApiBridgeError::new("FAILED", error.to_string()))?;
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|error| ApiBridgeError::new("FAILED", error.to_string()))?;
    let (filename, destination) = unique_path(&directory, &stem, &extension);

    let downloaded =
        write_download_stream(&destination, response, total, cancel_rx, &on_progress).await;
    lock_map(&state.downloads).remove(&download_id);
    let bytes = downloaded?;
    Ok(DownloadResult {
        filename,
        saved_path: destination.display().to_string(),
        bytes,
    })
}

#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub(crate) fn api_download_cancel(state: State<'_, ApiState>, download_id: &str) {
    if let Some(cancel) = lock_map(&state.downloads).remove(download_id) {
        let _ = cancel.send(true);
    }
}
