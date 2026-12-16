//! The web page and the status it reads.

use std::sync::Arc;

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use infermesh::{
    backend::echo::EchoBackend,
    config::{Config, Secret},
    server::{router, AppState},
};
use serde_json::Value;
use tower::ServiceExt;

fn app(config: Config) -> Router {
    router(AppState::new(Arc::new(EchoBackend::default()), config))
}

async fn get(app: &Router, path: &str) -> (StatusCode, String, String) {
    let request = Request::get(path).body(Body::empty()).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, content_type, String::from_utf8_lossy(&body).into())
}

#[tokio::test]
async fn serves_the_page_and_its_files() {
    let app = app(Config::default());
    for (path, content_type) in [
        ("/", "text/html"),
        ("/ui/app.js", "text/javascript"),
        ("/ui/style.css", "text/css"),
    ] {
        let (status, given, body) = get(&app, path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(given.starts_with(content_type), "{path}: {given}");
        assert!(!body.is_empty(), "{path}");
    }
}

#[tokio::test]
async fn the_page_may_only_load_its_own_files() {
    let request = Request::get("/").body(Body::empty()).unwrap();
    let response = app(Config::default()).oneshot(request).await.unwrap();
    let policy = response.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap();
    assert!(policy.contains("default-src 'none'"));
    assert!(!policy.contains("unsafe"));
}

#[tokio::test]
async fn status_describes_the_workers() {
    let (status, _, body) = get(&app(Config::default()), "/v1/status").await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["policy"], "least-in-flight/1");
    assert_eq!(body["workers"].as_array().map(Vec::len), Some(1));
    assert_eq!(body["workers"][0]["usable"], true);
    assert_eq!(body["totals"]["requests"]["succeeded"], 0);
}

#[tokio::test]
async fn with_a_key_the_page_is_open_but_the_data_is_not() {
    let app = app(Config {
        api_key: Some(Secret::new("a-long-enough-test-key")),
        ..Config::default()
    });
    assert_eq!(get(&app, "/").await.0, StatusCode::OK);
    assert_eq!(get(&app, "/v1/status").await.0, StatusCode::UNAUTHORIZED);
}
