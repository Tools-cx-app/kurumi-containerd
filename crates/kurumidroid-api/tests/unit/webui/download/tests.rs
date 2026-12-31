// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::io::Write as _;

use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use kurumidroid_config::WebUiConfig;
use tokio::{
    io::{AsyncBufReadExt as _, BufReader},
    net::TcpListener,
};
use tower::ServiceExt as _;
use xz2::write::XzEncoder;

use super::*;
use super::super::routes;

fn bundle() -> Vec<u8> {
    let mut tar = tar::Builder::new(XzEncoder::new(Vec::new(), 1));
    for path in [
        "index.html",
        "boot.js",
        "files.js",
        "terminal.js",
        "browser.css",
        "xterm.css",
        "xterm.mjs",
        "addon-fit.mjs",
        "app/manifest.webmanifest",
        "app/favicon.ico",
        "app/icon-180.png",
        "app/icon-192.png",
        "app/icon-512.png",
        "pkg-web/kurumidroid_webui.js",
        "tessera/fonts/NotoSansSC.otf",
        "tessera/fonts/FiraMono.ttf",
        "pkg-web/kurumidroid_webui_bg.wasm",
        "private.txt",
    ] {
        let data: &[u8] = if Path::new(path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
        {
            b"\0asm\x01\0\0\0"
        } else {
            path.as_bytes()
        };
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_cksum();
        tar.append_data(&mut header, path, data).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

async fn reply(listener: &TcpListener, status: &str, headers: &str, body: &[u8]) -> String {
    let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let mut input = BufReader::new(&mut stream);
    let mut request = String::new();
    while !request.ends_with("\r\n\r\n") {
        assert_ne!(input.read_line(&mut request).await.unwrap(), 0);
    }
    let head = format!("HTTP/1.1 {status}\r\nConnection: close\r\n{headers}\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
    stream.shutdown().await.unwrap();
    request.to_ascii_lowercase()
}

async fn fetch(home: &Path, url: &str) -> axum::response::Response {
    let config = WebUiConfig {
        url: url.to_owned(),
        enable: true,
    };
    let request = Request::get("/ui/").body(Body::empty()).unwrap();
    routes(&config, home).oneshot(request).await.unwrap()
}

#[tokio::test]
async fn default_webui_serves_the_matching_github_release_from_cache() {
    let home = tempfile::tempdir().unwrap();
    let config = WebUiConfig::default();
    let remote = Remote::new(home.path(), &config.url);
    let version = env!("CARGO_PKG_VERSION");
    let release =
        format!("https://github.com/Tools-cx-app/kurumidroid/releases/download/v{version}");
    assert_eq!(
        remote.url,
        format!("{release}/kurumidroid-{version}-webui.tar.xz")
    );
    drop(prepare(&remote.cache).unwrap());
    open_private(&remote.cache.with_extension("tar.xz"))
        .unwrap()
        .write_all(&bundle())
        .unwrap();

    let site = routes(&config, home.path());
    let get = |uri: &str| {
        site.clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
    };
    let entry = get("/ui/").await.unwrap();
    assert_eq!(entry.status(), StatusCode::OK);
    assert_eq!(
        entry.headers()[header::CONTENT_TYPE],
        "text/html; charset=utf-8"
    );
    assert_eq!(
        to_bytes(entry.into_body(), 512).await.unwrap().as_ref(),
        b"index.html"
    );
    for uri in [
        "/ui/index.html",
        "/ui/boot.js",
        "/ui/files.js",
        "/ui/terminal.js",
        "/ui/xterm.mjs",
        "/ui/addon-fit.mjs",
        "/ui/xterm.css",
        "/ui/browser.css",
        "/ui/app/manifest.webmanifest",
        "/ui/pkg-web/kurumidroid_webui.js",
    ] {
        assert_eq!(get(uri).await.unwrap().status(), StatusCode::OK, "{uri}");
    }
    let wasm = get("/ui/pkg-web/kurumidroid_webui_bg.wasm").await.unwrap();
    assert_eq!(wasm.status(), StatusCode::OK);
    assert_eq!(wasm.headers()[header::CONTENT_TYPE], "application/wasm");
    assert_eq!(
        get("/ui/private.txt").await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn interrupted_response_resumes_after_restart_and_reuses_verified_cache() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/site", listener.local_addr().unwrap());
    let bytes = bundle();
    let size = bytes.len();
    let cut = size / 2;
    let first = format!("Content-Length: {size}\r\nETag: \"v1\"\r\n");
    let (response, _) = tokio::join!(
        fetch(home.path(), &url),
        reply(&listener, "200 OK", &first, &bytes[..cut])
    );
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let cache = Remote::new(home.path(), &url).cache;
    assert!(!cache.with_extension("tar.xz").exists());
    assert_eq!(
        fs::read(cache.with_extension("part")).unwrap(),
        &bytes[..cut]
    );

    let rest = format!(
        "Content-Range: bytes {cut}-{}/{size}\r\nContent-Length: {}\r\nETag: \"v1\"\r\n",
        size - 1,
        size - cut
    );
    let (response, request) = tokio::join!(
        fetch(home.path(), &url),
        reply(&listener, "206 Partial Content", &rest, &bytes[cut..])
    );
    assert!(request.contains(&format!("\r\nrange: bytes={cut}-\r\n")));
    assert!(request.contains("\r\nif-range: \"v1\"\r\n"));
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(response.into_body(), 512).await.unwrap().as_ref(),
        b"index.html"
    );
    assert!(!cache.with_extension("part").exists());
    assert_eq!(fs::read(cache.with_extension("tar.xz")).unwrap(), bytes);
    drop(listener);
    let cached = Remote::new(home.path(), &url);
    assert_eq!(
        cached.get("boot.js").await.unwrap().unwrap().as_ref(),
        b"boot.js"
    );
    assert!(cached.get("private.txt").await.unwrap().is_none());
}

#[tokio::test]
async fn range_ignored_or_rejected_restarts_without_appending() {
    let bytes = bundle();
    for status in ["200 OK", "206 Partial Content", "416 Range Not Satisfiable"] {
        let home = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/site", listener.local_addr().unwrap());
        let cache = Remote::new(home.path(), &url).cache;
        drop(prepare(&cache).unwrap());
        fs::write(cache.with_extension("part"), b"old").unwrap();
        let serve = async {
            if status != "200 OK" {
                let request =
                    reply(&listener, status, "Content-Range: bytes 0-2/3\r\n", b"bad").await;
                assert!(request.contains("\r\nrange: bytes=3-\r\n"));
            }
            let request = reply(&listener, "200 OK", "ETag: \"v2\"\r\n", &bytes).await;
            assert_eq!(
                request.contains("\r\nrange: bytes=3-\r\n"),
                status == "200 OK"
            );
        };
        let (response, ()) = tokio::join!(fetch(home.path(), &url), serve);
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(fs::read(cache.with_extension("tar.xz")).unwrap(), bytes);
    }
}

#[tokio::test]
async fn damaged_archive_is_never_published() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/site", listener.local_addr().unwrap());
    let mut bytes = bundle();
    bytes.pop();
    let (response, _) = tokio::join!(
        fetch(home.path(), &url),
        reply(&listener, "200 OK", "", &bytes)
    );
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let cache = Remote::new(home.path(), &url).cache;
    assert!(!cache.with_extension("tar.xz").exists());
    assert!(!cache.with_extension("part").exists());
}
