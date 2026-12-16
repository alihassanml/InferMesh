//! Overload through the HTTP interface.

use std::{sync::Arc, time::Duration};

use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use infermesh::{
    backend::echo::EchoBackend,
    config::Config,
    server::{router, AppState},
};
use serde_json::{json, Value};
use tower::ServiceExt;

/// One slot, one place in the line, and a backend that takes a moment.
fn small_gateway(queue_wait: Duration) -> (Router, AppState) {
    let slow = EchoBackend {
        delay: Duration::from_millis(100),
        ..EchoBackend::default()
    };
    let config = Config {
        max_in_flight: Some(1),
        queue_size: 1,
        queue_wait_timeout: queue_wait,
        ..Config::default()
    };
    let state = AppState::new(Arc::new(slow), config);
    (router(state.clone()), state)
}

async fn chat(app: Router) -> (StatusCode, Value) {
    let body = json!({ "model": "echo", "messages": [{ "role": "user", "content": "hi" }] });
    let request = Request::post("/v1/chat/completions")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn a_full_line_gives_503() {
    let (app, state) = small_gateway(Duration::from_secs(5));
    let (a, b, c) = tokio::join!(chat(app.clone()), chat(app.clone()), chat(app.clone()));
    let mut statuses = [a.0, b.0, c.0];
    statuses.sort();
    assert_eq!(
        statuses,
        [
            StatusCode::OK,
            StatusCode::OK,
            StatusCode::SERVICE_UNAVAILABLE
        ]
    );
    let refused = [a, b, c]
        .into_iter()
        .find(|(status, _)| *status != StatusCode::OK)
        .unwrap();
    assert_eq!(refused.1["error"]["code"], "queue_full");
    assert_eq!(state.scheduler.active(0), 0);
    assert_eq!(chat(app).await.0, StatusCode::OK);
}

#[tokio::test]
async fn waiting_too_long_gives_503() {
    let (app, state) = small_gateway(Duration::from_millis(10));
    let (a, b) = tokio::join!(chat(app.clone()), chat(app));
    let late = if a.0 == StatusCode::OK { b } else { a };
    assert_eq!(late.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(late.1["error"]["code"], "queue_timeout");
    assert_eq!(state.scheduler.queue_depth(), 0);
}

#[tokio::test]
async fn a_client_that_leaves_the_line_frees_its_place() {
    let (app, state) = small_gateway(Duration::from_secs(5));
    let first = tokio::spawn(chat(app.clone()));
    tokio::time::sleep(Duration::from_millis(20)).await;
    let second = tokio::spawn(chat(app.clone()));
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(state.scheduler.queue_depth(), 1);

    second.abort();
    assert!(second.await.unwrap_err().is_cancelled());
    assert_eq!(state.scheduler.queue_depth(), 0);
    assert_eq!(first.await.unwrap().0, StatusCode::OK);
    assert_eq!(state.scheduler.active(0), 0);
}
