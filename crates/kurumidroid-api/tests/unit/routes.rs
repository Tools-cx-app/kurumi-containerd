// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs;

use axum::{
    body::{Body, to_bytes},
    http::Request as HttpRequest,
};
use tower::ServiceExt as _;

use super::*;

fn fixture(read_only: bool) -> (tempfile::TempDir, App) {
    let home = tempfile::tempdir().unwrap();
    let app = Server::new(
        Client::for_parent(),
        Sha256::digest(b"test").into(),
        read_only,
        Vec::new(),
        home.path().to_owned(),
    );
    (home, app)
}

async fn call(app: &App, method: Method, path: &str, body: impl Into<Body>) -> Response {
    router(app.clone(), &WebUiConfig::default())
        .oneshot(
            HttpRequest::builder()
                .method(method)
                .uri(format!("/api/v1{path}"))
                .header(header::AUTHORIZATION, "Bearer test")
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.into())
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn text(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[test]
fn concurrent_mutations_reserve_each_name_until_the_lease_drops() {
    let (_home, app) = fixture(false);
    let start = std::sync::Barrier::new(4);
    let attempts = std::thread::scope(|scope| {
        let workers = [(); 4].map(|()| {
            scope.spawn(|| {
                start.wait();
                app.reserve_mutation("demo")
            })
        });
        workers.map(|worker| worker.join().unwrap())
    });
    assert_eq!(attempts.iter().filter(|result| result.is_ok()).count(), 1);
    for error in attempts.iter().filter_map(|result| result.as_ref().err()) {
        assert_eq!(error.0, StatusCode::CONFLICT);
    }
    let _other = app.reserve_mutation("other").unwrap();
    drop(attempts);
    assert!(app.reserve_mutation("demo").is_ok());
    assert!(app.reserve_mutation("other").is_err());
}

#[tokio::test]
async fn bearer_required_and_read_only_blocks_mutations() {
    let (_home, app) = fixture(true);
    for token in ["", "Bearer invalid", "Basic test"] {
        let request = HttpRequest::builder()
            .uri("/api/v1/health")
            .header(header::AUTHORIZATION, token)
            .body(Body::empty())
            .unwrap();
        let response = router(app.clone(), &WebUiConfig::default())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(
        call(&app, Method::GET, "/health", "").await.status(),
        StatusCode::OK
    );
    for path in [
        "/files",
        "/containers/app/stop",
        "/containers/import",
        "/configs/app",
        "/configs/app/validate",
        "/containers/app/services",
        "/containers/app/terminal",
        "/terminals/123",
    ] {
        assert_eq!(
            call(&app, Method::POST, path, "").await.status(),
            StatusCode::FORBIDDEN
        );
    }
}

#[tokio::test]
async fn daemon_status_advertises_write_policy() {
    for read_only in [false, true] {
        let (_home, app) = fixture(read_only);
        let response = call(&app, Method::GET, "/daemon/status", "").await;
        let status: Value = serde_json::from_str(&text(response).await).unwrap();
        assert_eq!(status["data"]["read_only"], read_only);
        assert!(status["data"]["available"].is_boolean());
    }
}

#[tokio::test]
async fn webui_is_public_but_rest_and_streams_require_authentication() {
    let (_home, app) = fixture(true);
    let routes = router(app, &WebUiConfig::default());
    let get = |uri: &str| {
        let request = HttpRequest::builder().uri(uri).body(Body::empty()).unwrap();
        routes.clone().oneshot(request)
    };
    let redirect = get("/ui").await.unwrap();
    assert_eq!(redirect.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(redirect.headers()[header::LOCATION], "/ui/");
    let entry = get("/ui/").await.unwrap();
    assert_eq!(entry.status(), StatusCode::OK);
    assert_eq!(
        entry.headers()[header::CONTENT_TYPE],
        "text/html; charset=utf-8"
    );
    let entry = text(entry).await;
    assert!(entry.contains("./boot.js"));
    assert!(entry.contains(r#"<canvas id="kurumidroid_webui""#));
    assert!(!entry.contains("<form"));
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
    for uri in [
        "/ui/pkg-web/kurumidroid_webui.d.ts",
        "/ui/private.js",
        "/ui/%2e%2e/Cargo.toml",
    ] {
        assert_eq!(get(uri).await.unwrap().status(), StatusCode::NOT_FOUND);
    }
    for uri in [
        "/api/v1/health",
        "/api/v1/configs/app",
        "/api/v1/stats/stream",
        "/api/v1/logs/boot/stream",
    ] {
        assert_eq!(get(uri).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn disabling_webui_does_not_download_or_disable_authenticated_api_routes() {
    let (home, app) = fixture(false);
    let webui = WebUiConfig {
        enable: false,
        url: "https://example.com/disabled.tar.xz".into(),
    };
    let routes = router(app, &webui);
    for uri in [
        "/ui",
        "/ui/",
        "/ui/boot.js",
        "/ui/pkg-web/kurumidroid_webui_bg.wasm",
    ] {
        let request = HttpRequest::builder().uri(uri).body(Body::empty()).unwrap();
        let response = routes.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
    }
    assert!(!home.path().join(".kurumidroid/webui").exists());
    for uri in ["/api/v1/health", "/api/v1/stats/stream"] {
        let request = HttpRequest::builder().uri(uri).body(Body::empty()).unwrap();
        let response = routes.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    let request = HttpRequest::builder()
        .uri("/api/v1/health")
        .header(header::AUTHORIZATION, "Bearer test")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        routes.oneshot(request).await.unwrap().status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn editor_validates_without_publishing_or_returning_listener_settings() {
    let (home, app) = fixture(false);
    let path = home.path().join(".kurumidroid/config.json");
    let original = json!({"runtime":{},"container":{"name":"app","rootfs":"app.rootfs"}});
    fs::create_dir(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        json!({"listen":{"token":"private"},"containers":[original]}).to_string(),
    )
    .unwrap();
    let response = call(&app, Method::GET, "/configs/app", "").await;
    assert_eq!(
        serde_json::from_str::<Value>(&text(response).await).unwrap(),
        json!({"data":original})
    );
    for (source,valid) in [(original.to_string(),true),("{".to_owned(),false), (json!({"runtime":{},"container":{"name":"app","rootfs":"a","network_options":{"prefix":33}}}).to_string(),false)] {
        let response = call(&app, Method::POST, "/configs/app/validate", json!({"source":source}).to_string()).await;
        let validation:Value = serde_json::from_str(&text(response).await).unwrap();
        assert_eq!(validation["data"]["valid"],valid);
    }
    assert_eq!(
        ConfigEntry::in_home(home.path(), "app".into())
            .unwrap()
            .source()
            .unwrap(),
        Some(original)
    );
}

#[tokio::test]
async fn command_routes_validate_before_dispatch() {
    let (_home, app) = fixture(false);
    for (path, body) in [
        (
            "/containers/app/services",
            json!({"action":"run","unit":"app"}),
        ),
        (
            "/containers/app/services",
            json!({"action":"stop","unit":"--all"}),
        ),
        ("/containers/app/terminal", json!({"rows":0,"columns":80})),
        (
            "/terminals/00000000-0000-0000-0000-000000000000",
            json!({"resize":{"rows":24,"columns":0}}),
        ),
    ] {
        assert_eq!(
            call(&app, Method::POST, path, body.to_string())
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn log_routes_require_the_api_prefix() {
    let (_home, app) = fixture(true);
    for path in ["/v1/logs/boot", "/v1/logs/daemon", "/v1/logs/boot/stream"] {
        let request = HttpRequest::builder()
            .uri(path)
            .header(header::AUTHORIZATION, "Bearer test")
            .body(Body::empty())
            .unwrap();
        let response = router(app.clone(), &WebUiConfig::default())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn log_history_is_available_in_read_only_mode() {
    let (_home, app) = fixture(true);
    for source in ["boot", "daemon"] {
        let path = format!("/logs/{source}?tail=0");
        let response = call(&app, Method::GET, &path, "").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(text(response).await, r#"{"data":[]}"#);
    }
    assert_eq!(
        call(&app, Method::GET, "/logs/unknown", "").await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, Method::GET, "/logs/daemon?tail=1001", "")
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn log_stream_follows_live_records_and_resumes_from_history() {
    use std::os::unix::net::UnixDatagram;

    use futures_util::StreamExt as _;

    let (_home, app) = fixture(true);
    let (_client, client) = UnixDatagram::pair().unwrap();
    let (daemon_writer, daemon) = UnixDatagram::pair().unwrap();
    let (console, container) = UnixDatagram::pair().unwrap();
    app.logs
        .listen(LogReceivers {
            client,
            daemon,
            container,
        })
        .unwrap();
    let request = || HttpRequest::builder().uri("/api/v1/logs/boot/stream?tail=0");
    let send = |builder: axum::http::request::Builder| {
        router(app.clone(), &WebUiConfig::default()).oneshot(builder.body(Body::empty()).unwrap())
    };
    assert_eq!(
        send(request()).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let authorized = || request().header(header::AUTHORIZATION, "Bearer test");
    let response = send(authorized()).await.unwrap();
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream"
    );
    let mut stream = response.into_body().into_data_stream();
    daemon_writer.send(b"other source\n").unwrap();
    let records = format!("[first] hello\n{}", "[second] world\n".repeat(200));
    console.send(records.as_bytes()).unwrap();
    let first = tokio::time::timeout(Duration::from_secs(2), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let first = std::str::from_utf8(&first).unwrap();
    assert!(first.contains("event: log") && first.contains("first"));
    drop(stream);
    let history = call(&app, Method::GET, "/logs/boot", "").await;
    let result: Value = serde_json::from_str(&text(history).await).unwrap();
    let lines = result["data"].as_array().unwrap();
    assert_eq!(lines.len(), 201);
    assert_eq!(lines[0]["message"], "[first] hello");
    assert_eq!(lines[200]["message"], "[second] world");
    let named = call(&app, Method::GET, "/logs/first/boot", "").await;
    let named: Value = serde_json::from_str(&text(named).await).unwrap();
    assert_eq!(
        named["data"],
        json!([{"id":lines[0]["id"], "message":"hello"}])
    );
    let id = lines[0]["id"].as_str().unwrap();
    assert!(first.contains(id));
    let response = send(authorized().header("last-event-id", id))
        .await
        .unwrap();
    let mut resumed = response.into_body().into_data_stream();
    let second = tokio::time::timeout(Duration::from_secs(2), resumed.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let second = std::str::from_utf8(&second).unwrap();
    assert!(second.contains("second") && !second.contains("first"));
    let response = send(authorized().header("last-event-id", "invalid"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn invalid_names_and_arbitrary_file_arguments_are_rejected() {
    let (_home, app) = fixture(false);
    for (path, body) in [
        ("/containers/a%2Fb/start", ""),
        ("/containers/app/backup", r#"{"format":"../../test"}"#),
        ("/containers/app/install", r#"{"archive":"/tmp/test"}"#),
    ] {
        let response = call(&app, Method::POST, path, body).await;
        assert!(response.status().is_client_error());
        let value: Value = serde_json::from_str(&text(response).await).unwrap();
        assert!(value["error"]["code"].is_string());
    }
}

#[tokio::test]
async fn upload_download_delete_and_failed_import_event() {
    let (home, app) = fixture(false);
    let payload = "a".repeat(100_000);
    let response = call(&app, Method::POST, "/files", payload.clone()).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let uploaded: Value = serde_json::from_str(&text(response).await).unwrap();
    let id = uploaded["data"]["file_id"].as_str().unwrap();
    let path = format!("/files/{id}");
    assert_eq!(
        text(call(&app, Method::GET, &path, "").await).await,
        payload
    );
    let input = json!({"name":"example","file_id":id}).to_string();
    let response = call(&app, Method::POST, "/containers/import", input).await;
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let job: Value = serde_json::from_str(&text(response).await).unwrap();
    let task = job["data"]["id"].as_str().unwrap();
    let response = call(&app, Method::GET, &format!("/tasks/{task}/stream"), "").await;
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream"
    );
    let events = tokio::time::timeout(Duration::from_secs(5), text(response))
        .await
        .unwrap();
    assert!(events.contains("event: task.failed"), "{events}");
    assert!(!events.contains(home.path().to_str().unwrap()));
    assert_eq!(
        call(&app, Method::DELETE, &path, "").await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, Method::GET, &path, "").await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(home.path().read_dir().unwrap().count(), 0);
}

#[tokio::test]
async fn sse_closes_on_shutdown() {
    let (_home, app) = fixture(false);
    let response = events::subscribe(&app, |_sender| std::future::pending());
    app.shutdown.send_replace(true);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), text(response))
            .await
            .unwrap(),
        ""
    );
}
