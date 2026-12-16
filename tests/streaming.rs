//! Streaming: format, timeouts, disconnects, slow clients and shutdown.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    body::Body,
    http::{Request, StatusCode},
    response::Response,
};
use futures_util::{stream, StreamExt};
use http_body_util::BodyExt;
use infermesh::{
    backend::{
        echo::EchoBackend, BackendCapabilities, BackendError, BackendEvent, BackendRequest,
        BackendStream, HealthStatus, InferenceBackend, ModelDescriptor,
    },
    config::Config,
    server::{router, AppState},
};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

/// Records that the backend stream was released.
struct Released(Arc<AtomicBool>);

impl Drop for Released {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Sends one piece and then nothing, or pieces without end.
struct TestBackend {
    endless: bool,
    released: Arc<AtomicBool>,
}

#[async_trait]
impl InferenceBackend for TestBackend {
    async fn health(&self) -> HealthStatus {
        HealthStatus::Healthy
    }

    async fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            streaming: true,
            cancellation: true,
        }
    }

    async fn models(&self) -> Result<Vec<ModelDescriptor>, BackendError> {
        Ok(vec![ModelDescriptor { id: "echo".into() }])
    }

    async fn generate(
        &self,
        _request: BackendRequest,
        _cancel: CancellationToken,
    ) -> Result<BackendStream, BackendError> {
        let guard = Released(self.released.clone());
        let endless = self.endless;
        Ok(Box::pin(stream::unfold(
            (0_u64, guard),
            move |(sent, guard)| async move {
                if sent > 0 && !endless {
                    std::future::pending::<()>().await;
                }
                let event = Ok(BackendEvent::Delta("x".to_string()));
                Some((event, (sent + 1, guard)))
            },
        )))
    }
}

fn test_backend(endless: bool) -> (Arc<TestBackend>, Arc<AtomicBool>) {
    let released = Arc::new(AtomicBool::new(false));
    let backend = TestBackend {
        endless,
        released: released.clone(),
    };
    (Arc::new(backend), released)
}

async fn start(state: AppState) -> Response {
    let body = json!({
        "model": "echo",
        "stream": true,
        "messages": [{ "role": "user", "content": "one two" }]
    });
    let request = Request::post("/v1/chat/completions")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    router(state).oneshot(request).await.unwrap()
}

async fn text_of(response: Response) -> String {
    let collected = tokio::time::timeout(Duration::from_secs(5), response.into_body().collect())
        .await
        .expect("the stream must end")
        .unwrap();
    String::from_utf8(collected.to_bytes().to_vec()).unwrap()
}

async fn wait_for(flag: &AtomicBool) {
    for _ in 0..200 {
        if flag.load(Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the backend stream was not released");
}

#[tokio::test]
async fn sends_correct_events() {
    let response = start(AppState::new(
        Arc::new(EchoBackend::default()),
        Config::default(),
    ))
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    assert!(response.headers().contains_key("x-request-id"));

    let text = text_of(response).await;
    let events: Vec<&str> = text
        .split_terminator("\n\n")
        .map(|event| event.strip_prefix("data: ").unwrap())
        .collect();
    assert_eq!(events.last(), Some(&"[DONE]"));
    let chunks: Vec<Value> = events[..events.len() - 1]
        .iter()
        .map(|event| serde_json::from_str(event).unwrap())
        .collect();
    assert_eq!(chunks[0]["object"], "chat.completion.chunk");
    assert_eq!(chunks[0]["choices"][0]["delta"]["role"], "assistant");
    let content: String = chunks
        .iter()
        .filter_map(|chunk| chunk["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(content, "one two");
    assert_eq!(
        chunks.last().unwrap()["choices"][0]["finish_reason"],
        "stop"
    );
}

#[tokio::test]
async fn no_first_token_gives_504() {
    let slow = EchoBackend {
        delay: Duration::from_secs(5),
        ..EchoBackend::default()
    };
    let config = Config {
        first_token_timeout: Duration::from_millis(20),
        ..Config::default()
    };
    let response = start(AppState::new(Arc::new(slow), config)).await;
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
}

#[tokio::test]
async fn a_silent_stream_ends_with_an_error_event() {
    let (backend, released) = test_backend(false);
    let config = Config {
        idle_timeout: Duration::from_millis(30),
        ..Config::default()
    };
    let text = text_of(start(AppState::new(backend, config)).await).await;
    assert!(text.contains("request_timeout"), "{text}");
    assert!(!text.contains("[DONE]"), "{text}");
    wait_for(&released).await;
}

#[tokio::test]
async fn a_disconnect_releases_the_backend() {
    let (backend, released) = test_backend(false);
    let response = start(AppState::new(backend, Config::default())).await;
    let mut body = response.into_body().into_data_stream();
    body.next().await.unwrap().unwrap();
    assert!(!released.load(Ordering::SeqCst));
    drop(body);
    wait_for(&released).await;
}

#[tokio::test]
async fn a_client_that_stops_reading_is_timed_out() {
    let (backend, released) = test_backend(true);
    let config = Config {
        request_timeout: Duration::from_millis(100),
        ..Config::default()
    };
    // The response is kept but never read.
    let response = start(AppState::new(backend, config)).await;
    wait_for(&released).await;
    drop(response);
}

#[tokio::test]
async fn shutdown_stops_running_and_new_requests() {
    let (backend, released) = test_backend(false);
    let state = AppState::new(backend, Config::default());
    let shutdown = state.shutdown.clone();
    let running = start(state.clone()).await;

    shutdown.draining.cancel();
    assert_eq!(start(state).await.status(), StatusCode::SERVICE_UNAVAILABLE);
    // The running request continues until the drain time is over.
    assert!(!released.load(Ordering::SeqCst));
    shutdown.abort.cancel();
    assert!(text_of(running).await.contains("shutting_down"));
    wait_for(&released).await;
}
