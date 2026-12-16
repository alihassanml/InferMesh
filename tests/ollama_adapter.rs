//! The adapter against a pretend model server on this computer. No model runs.

use std::sync::{Arc, Mutex};

use axum::{
    body::Body,
    http::{Request, StatusCode},
    routing::{get, post},
    Json, Router,
};
use http_body_util::BodyExt;
use infermesh::{
    backend::openai::OpenAiBackend,
    config::Config,
    server::{router, AppState},
};
use serde_json::{json, Value};
use tower::ServiceExt;

type Seen = Arc<Mutex<Option<Value>>>;

/// Starts the pretend server and returns its address and the last chat body.
async fn pretend_server(chat_status: StatusCode) -> (String, Seen) {
    let seen: Seen = Arc::default();
    let record = seen.clone();
    let app = Router::new()
        .route(
            "/v1/models",
            get(|| async { Json(json!({ "data": [{ "id": "tiny" }, { "id": "other" }] })) }),
        )
        .route(
            "/v1/chat/completions",
            post(move |Json(body): Json<Value>| async move {
                *record.lock().unwrap() = Some(body);
                let reply = json!({ "choices": [{
                    "message": { "role": "assistant", "content": "hi" },
                    "finish_reason": "length"
                }] });
                (chat_status, Json(reply))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, seen)
}

async fn chat(url: &str, model: &str) -> (StatusCode, Value) {
    let app = router(AppState::new(
        Arc::new(OpenAiBackend::new(url, "tiny", "none").unwrap()),
        Config::default(),
    ));
    let body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": "hello" }],
        "max_tokens": 5
    });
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
async fn sends_the_request_and_maps_the_answer() {
    let (url, seen) = pretend_server(StatusCode::OK).await;
    let (status, body) = chat(&url, "tiny").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["choices"][0]["message"]["content"], "hi");
    assert_eq!(body["choices"][0]["finish_reason"], "length");

    let sent = seen.lock().unwrap().clone().unwrap();
    assert_eq!(sent["model"], "tiny");
    assert_eq!(sent["max_tokens"], 5);
    assert_eq!(sent["stream"], false);
    assert_eq!(sent["reasoning_effort"], "none");
    assert!(sent.get("temperature").is_none());
}

#[tokio::test]
async fn only_the_configured_model_is_offered() {
    let (url, seen) = pretend_server(StatusCode::OK).await;
    let (status, _) = chat(&url, "other").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(seen.lock().unwrap().is_none());
}

#[tokio::test]
async fn backend_error_gives_502() {
    let (url, _) = pretend_server(StatusCode::INTERNAL_SERVER_ERROR).await;
    let (status, body) = chat(&url, "tiny").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body["error"]["code"], "backend_failure");
}

#[tokio::test]
async fn backend_down_gives_503() {
    // Port 1 has no server.
    let (status, body) = chat("http://127.0.0.1:1", "tiny").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["code"], "no_eligible_worker");
}

#[tokio::test]
async fn streams_from_the_model_server() {
    let app = Router::new()
        .route(
            "/v1/models",
            get(|| async { Json(json!({ "data": [{ "id": "tiny" }] })) }),
        )
        .route(
            "/v1/chat/completions",
            post(|| async {
                concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"hel\"},\"finish_reason\":null}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"},\"finish_reason\":\"stop\"}]}\n\n",
                    "data: [DONE]\n\n"
                )
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let gateway = router(AppState::new(
        Arc::new(OpenAiBackend::new(&url, "tiny", "none").unwrap()),
        Config::default(),
    ));
    let body = json!({
        "model": "tiny",
        "stream": true,
        "messages": [{ "role": "user", "content": "hello" }]
    });
    let request = Request::post("/v1/chat/completions")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = gateway.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(text.contains(r#""content":"hel""#), "{text}");
    assert!(text.contains(r#""content":"lo""#), "{text}");
    assert!(text.contains(r#""finish_reason":"stop""#), "{text}");
    assert!(text.ends_with("data: [DONE]\n\n"), "{text}");
}
