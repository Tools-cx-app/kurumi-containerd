// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use axum::{
    Router,
    body::Body,
    extract::Path,
    http::{StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "${KURUMIDROID_WEBUI_DIR}/"]
#[include = "app/*"]
#[include = "pkg-web/kurumidroid_webui.js"]
#[include = "pkg-web/kurumidroid_webui_bg.wasm"]
#[include = "tessera/**"]
struct Assets;

pub fn routes() -> Router {
    Router::new()
        .route("/ui", get(async || Redirect::permanent("/ui/")))
        .route("/ui/", get(launch))
        .route("/ui/index.html", get(launch))
        .route(
            "/ui/boot.js",
            get(async || javascript(include_str!("../../../webui/src/boot.js"))),
        )
        .route(
            "/ui/files.js",
            get(async || javascript(include_str!("../../../webui/src/api/files.js"))),
        )
        .route(
            "/ui/browser.css",
            get(async || {
                response(
                    "text/css; charset=utf-8",
                    include_str!("../../../webui/src/browser.css"),
                )
            }),
        )
        .route(
            "/ui/{*path}",
            get(async |Path(path): Path<String>| asset(&path)),
        )
}

async fn launch() -> Response {
    response(
        "text/html; charset=utf-8",
        r#"<!doctype html>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<title>Kurumidroid</title>
<link rel="icon" href="./app/favicon.ico">
<link rel="apple-touch-icon" href="./app/icon-180.png">
<link rel="manifest" href="./app/manifest.webmanifest">
<link rel="stylesheet" href="./browser.css">
<script type="module" src="./boot.js"></script>
<canvas id="kurumidroid_webui"></canvas>"#,
    )
}

fn javascript(source: &'static str) -> Response {
    response("text/javascript; charset=utf-8", source)
}

fn asset(path: &str) -> Response {
    let mime = match path {
        "terminal.js" => return javascript(include_str!("../../../webui/src/api/terminal.js")),
        "xterm.mjs" => {
            return javascript(concat!(
                "/*\n",
                include_str!("../../../webui/vendor/xterm/xterm-LICENSE"),
                "*/\n",
                include_str!("../../../webui/vendor/xterm/xterm.mjs")
            ));
        }
        "addon-fit.mjs" => {
            return javascript(concat!(
                "/*\n",
                include_str!("../../../webui/vendor/xterm/addon-fit-LICENSE"),
                "*/\n",
                include_str!("../../../webui/vendor/xterm/addon-fit.mjs")
            ));
        }
        "xterm.css" => {
            return response(
                "text/css; charset=utf-8",
                include_str!("../../../webui/vendor/xterm/xterm.css"),
            );
        }
        "pkg-web/kurumidroid_webui.js" => "text/javascript; charset=utf-8",
        "pkg-web/kurumidroid_webui_bg.wasm" => "application/wasm",
        "app/manifest.webmanifest" => "application/manifest+json",
        "app/favicon.ico" => "image/x-icon",
        "app/icon-180.png" | "app/icon-192.png" | "app/icon-512.png" => "image/png",
        _ if path.starts_with("tessera/") => match path.rsplit_once('.').map(|(_, ext)| ext) {
            Some("otf") => "font/otf",
            Some("ttf") => "font/ttf",
            Some("svg") => "image/svg+xml",
            Some("LICENSE") => "text/plain; charset=utf-8",
            _ => return StatusCode::NOT_FOUND.into_response(),
        },
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let Some(file) = Assets::get(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    response(mime, file.data)
}

fn response(mime: &'static str, body: impl Into<Body>) -> Response {
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "no-cache"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY,
                "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'"),
        ],
        body.into(),
    ).into_response()
}
