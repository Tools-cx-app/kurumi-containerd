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
#[folder = "../../webui/static/"]
struct Host;

#[derive(RustEmbed)]
#[folder = "../../webui/gen/web/"]
#[allow_missing = true]
struct Assets;

pub fn routes() -> Router {
    Router::new()
        .route("/ui", get(async || Redirect::permanent("/ui/")))
        .route("/ui/", get(async || asset("index.html")))
        .route(
            "/ui/{*path}",
            get(async |Path(path): Path<String>| asset(&path)),
        )
}

fn asset(path: &str) -> Response {
    let mime = match path {
        "index.html" => "text/html; charset=utf-8",
        "boot.js" | "files.js" | "pkg-web/kurumi_webui.js" => "text/javascript; charset=utf-8",
        "host.css" => "text/css; charset=utf-8",
        "pkg-web/kurumi_webui_bg.wasm" => "application/wasm",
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
    let file = if path.contains('/') {
        Assets::get(path)
    } else {
        Host::get(path)
    };
    let Some(file) = file else {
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
        Body::from(file.data),
    ).into_response()
}
