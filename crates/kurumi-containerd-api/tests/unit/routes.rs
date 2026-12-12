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
    router(app.clone())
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

#[tokio::test]
async fn bearer_required_and_read_only_blocks_mutations() {
    let (_home, app) = fixture(true);
    for token in ["", "Bearer invalid", "Basic test"] {
        let request = HttpRequest::builder()
            .uri("/api/v1/health")
            .header(header::AUTHORIZATION, token)
            .body(Body::empty())
            .unwrap();
        let response = router(app.clone()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(
        call(&app, Method::GET, "/health", "").await.status(),
        StatusCode::OK
    );
    for path in ["/files", "/containers/app/stop", "/containers/import"] {
        assert_eq!(
            call(&app, Method::POST, path, "").await.status(),
            StatusCode::FORBIDDEN
        );
    }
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
