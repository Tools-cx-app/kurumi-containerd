// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

mod archive;
mod download;

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use kurumidroid_config::WebUiConfig;
use rust_embed::RustEmbed;

use download::Remote;

#[derive(RustEmbed)]
#[folder = "${KURUMIDROID_WEBUI_DIR}/"]
#[include = "app/*"]
#[include = "pkg-web/kurumidroid_webui.js"]
#[include = "pkg-web/kurumidroid_webui_bg.wasm"]
#[include = "tessera/**"]
struct Assets;

type Source = Option<Arc<Remote>>;

pub fn routes(config: &WebUiConfig, home: &std::path::Path) -> Router {
    if !config.enable {
        return Router::new();
    }
    let source = (!config.url.is_empty()).then(|| Arc::new(Remote::new(home, &config.url)));
    Router::new()
        .route("/ui", get(Redirect::permanent("/ui/")))
        .route(
            "/ui/",
            get(async |State(source): State<Source>| asset(source, "index.html").await),
        )
        .route(
            "/ui/{*path}",
            get(
                async |State(source): State<Source>, Path(path): Path<String>| {
                    asset(source, &path).await
                },
            ),
        )
        .with_state(source)
}

async fn asset(source: Source, path: &str) -> Response {
    let Some(mime) = content_type(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let body = match source {
        None => embedded(path),
        Some(remote) => match remote.get(path).await {
            Ok(bytes) => bytes.map(Body::from),
            Err(error) => {
                tracing::warn!(%error, "WebUI archive unavailable");
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    [(header::CACHE_CONTROL, "no-store")],
                )
                    .into_response();
            }
        },
    };
    let Some(body) = body else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "no-cache"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY,
                "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'"),
        ],
        body,
    ).into_response()
}

fn content_type(path: &str) -> Option<&'static str> {
    Some(match path {
        "index.html" => "text/html; charset=utf-8",
        "boot.js"
        | "files.js"
        | "terminal.js"
        | "xterm.mjs"
        | "addon-fit.mjs"
        | "pkg-web/kurumidroid_webui.js" => "text/javascript; charset=utf-8",
        "browser.css" | "xterm.css" => "text/css; charset=utf-8",
        "pkg-web/kurumidroid_webui_bg.wasm" => "application/wasm",
        "app/manifest.webmanifest" => "application/manifest+json",
        "app/favicon.ico" => "image/x-icon",
        "app/icon-180.png" | "app/icon-192.png" | "app/icon-512.png" => "image/png",
        _ if path.starts_with("tessera/")
            && !path.split('/').any(|part| matches!(part, "" | "." | "..")) =>
        {
            match path.rsplit_once('.')?.1 {
                "otf" => "font/otf",
                "ttf" => "font/ttf",
                "svg" => "image/svg+xml",
                "LICENSE" => "text/plain; charset=utf-8",
                _ => return None,
            }
        }
        _ => return None,
    })
}

fn embedded(path: &str) -> Option<Body> {
    let source = match path {
        "index.html" => include_str!("../../../webui/src/index.html"),
        "boot.js" => include_str!("../../../webui/src/boot.js"),
        "files.js" => include_str!("../../../webui/src/api/files.js"),
        "browser.css" => include_str!("../../../webui/src/browser.css"),
        "terminal.js" => include_str!("../../../webui/src/api/terminal.js"),
        "xterm.mjs" => concat!(
            "/*\n",
            include_str!("../../../webui/vendor/xterm/xterm-LICENSE"),
            "*/\n",
            include_str!("../../../webui/vendor/xterm/xterm.mjs")
        ),
        "addon-fit.mjs" => concat!(
            "/*\n",
            include_str!("../../../webui/vendor/xterm/addon-fit-LICENSE"),
            "*/\n",
            include_str!("../../../webui/vendor/xterm/addon-fit.mjs")
        ),
        "xterm.css" => include_str!("../../../webui/vendor/xterm/xterm.css"),
        _ => return Assets::get(path).map(|file| Body::from(file.data)),
    };
    Some(Body::from(source))
}
