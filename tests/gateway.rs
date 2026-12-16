//! Contract tests: the HTTP gateway with the fake backend. No network needed.

use std::{sync::Arc, time::Duration};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use infermesh::{
    backend::echo::EchoBackend,
    config::Config,
    server::{router, AppState},
};
use serde_json::{json, Value};
use tower::ServiceExt;

async fn send(backend: EchoBackend, config: Config, request: Request<Body>) -> (StatusCode, Value) {
    let app = router(AppState {
        backend: Arc::new(backend),
        config: Arc::new(config),
    });
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    assert!(
        response.headers().contains_key("x-request-id") || status == StatusCode::OK,
        "errors must carry a request ID"
    );
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn chat(body: Value) -> Request<Body> {
    Request::post("/v1/chat/completions")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn hello() -> Value {
    json!({ "model": "echo", "messages": [{ "role": "user", "content": "hello there world" }] })
}

fn get(path: &str) -> Request<Body> {
    Request::get(path).body(Body::empty()).unwrap()
}

#[tokio::test]
async fn answers_a_chat_request() {
    let (status, body) = send(EchoBackend::default(), Config::default(), chat(hello())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["object"], "chat.completion");
    assert_eq!(body["choices"][0]["message"]["role"], "assistant");
    assert_eq!(
        body["choices"][0]["message"]["content"],
        "hello there world"
    );
    assert_eq!(body["choices"][0]["finish_reason"], "stop");
}

#[tokio::test]
async fn stops_at_max_tokens() {
    let mut request = hello();
    request["max_tokens"] = json!(1);
    let (status, body) = send(EchoBackend::default(), Config::default(), chat(request)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["choices"][0]["message"]["content"], "hello ");
    assert_eq!(body["choices"][0]["finish_reason"], "length");
}

#[tokio::test]
async fn keeps_the_client_request_id() {
    let app = router(AppState {
        backend: Arc::new(EchoBackend::default()),
        config: Arc::new(Config::default()),
    });
    let mut request = chat(hello());
    request
        .headers_mut()
        .insert("x-request-id", "my-id-1".parse().unwrap());
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.headers()["x-request-id"], "my-id-1");
}

#[tokio::test]
async fn rejects_bad_requests() {
    let cases = [
        json!({ "model": "echo", "messages": [] }),
        json!({ "model": "echo", "messages": [{ "role": "robot", "content": "x" }] }),
        json!({ "model": "echo" }),
        json!({ "model": "echo", "messages": [{ "role": "user", "content": "x" }], "stream": true }),
        json!({ "model": "echo", "messages": [{ "role": "user", "content": "x" }], "n": 2 }),
        json!({ "model": "echo", "messages": [{ "role": "user", "content": "x" }], "temperature": 9 }),
    ];
    for case in cases {
        let (status, body) = send(
            EchoBackend::default(),
            Config::default(),
            chat(case.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{case}");
        assert_eq!(body["error"]["code"], "invalid_request", "{case}");
    }
}

#[tokio::test]
async fn rejects_a_body_that_is_too_large() {
    let config = Config {
        max_body_bytes: 20,
        ..Config::default()
    };
    let (status, body) = send(EchoBackend::default(), config, chat(hello())).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body["error"]["code"], "payload_too_large");
}

#[tokio::test]
async fn rejects_the_wrong_content_type() {
    let request = Request::post("/v1/chat/completions")
        .body(Body::from(hello().to_string()))
        .unwrap();
    let (status, _) = send(EchoBackend::default(), Config::default(), request).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

#[tokio::test]
async fn unknown_model_is_not_found() {
    let mut request = hello();
    request["model"] = json!("missing");
    let (status, body) = send(EchoBackend::default(), Config::default(), chat(request)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "model_not_found");
}

#[tokio::test]
async fn unhealthy_backend_gives_503() {
    let down = EchoBackend {
        healthy: false,
        ..EchoBackend::default()
    };
    let (status, body) = send(down.clone(), Config::default(), chat(hello())).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["code"], "no_eligible_worker");

    let (status, _) = send(down.clone(), Config::default(), get("/health/ready")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);

    let (status, _) = send(down, Config::default(), get("/health/live")).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn slow_backend_times_out() {
    let slow = EchoBackend {
        delay: Duration::from_secs(5),
        ..EchoBackend::default()
    };
    let config = Config {
        request_timeout: Duration::from_millis(20),
        ..Config::default()
    };
    let (status, body) = send(slow, config, chat(hello())).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(body["error"]["code"], "request_timeout");
}

#[tokio::test]
async fn lists_models() {
    let (status, body) = send(EchoBackend::default(), Config::default(), get("/v1/models")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"][0]["id"], "echo");
}
