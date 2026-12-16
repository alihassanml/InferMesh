//! Retries, the circuit breaker, the API key, metrics and a longer run.

use std::{
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    body::Body,
    http::{Request, StatusCode},
    response::Response,
    Router,
};
use futures_util::{stream, StreamExt};
use http_body_util::BodyExt;
use infermesh::{
    backend::{
        echo::EchoBackend, BackendCapabilities, BackendError, BackendEvent, BackendRequest,
        BackendStream, FinishReason, HealthStatus, InferenceBackend, ModelDescriptor,
    },
    config::{Config, Secret},
    scheduler::Breaker,
    server::{router, AppState},
};
use serde_json::json;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

/// Fails the first `failures` calls.
struct Flaky {
    failures: u32,
    error: BackendError,
    /// Fail after the first piece instead of before it.
    mid_stream: bool,
    calls: AtomicU32,
}

fn flaky(failures: u32, error: BackendError) -> Arc<Flaky> {
    Arc::new(Flaky {
        failures,
        error,
        mid_stream: false,
        calls: AtomicU32::new(0),
    })
}

impl Flaky {
    fn calls(&self) -> u32 {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl InferenceBackend for Flaky {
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
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if call < self.failures {
            if self.mid_stream {
                return Ok(Box::pin(stream::iter([
                    Ok(BackendEvent::Delta("o".to_string())),
                    Err(self.error),
                ])));
            }
            return Err(self.error);
        }
        Ok(Box::pin(stream::iter([
            Ok(BackendEvent::Delta("ok".to_string())),
            Ok(BackendEvent::Done(FinishReason::Stop)),
        ])))
    }
}

async fn chat(app: &Router, streaming: bool, key: Option<&str>) -> Response {
    let body = json!({
        "model": "echo",
        "stream": streaming,
        "messages": [{ "role": "user", "content": "hi" }]
    });
    let mut request =
        Request::post("/v1/chat/completions").header("content-type", "application/json");
    if let Some(key) = key {
        request = request.header("authorization", format!("Bearer {key}"));
    }
    let request = request.body(Body::from(body.to_string())).unwrap();
    app.clone().oneshot(request).await.unwrap()
}

async fn status(app: &Router) -> StatusCode {
    chat(app, false, None).await.status()
}

async fn text_of(response: Response) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn app_with(backends: Vec<Arc<dyn InferenceBackend>>, config: Config) -> Router {
    router(AppState::with_workers(backends, config))
}

#[tokio::test]
async fn a_temporary_failure_is_retried_on_another_worker() {
    let broken = flaky(u32::MAX, BackendError::Unavailable);
    let good = flaky(0, BackendError::Unavailable);
    let app = app_with(vec![broken.clone(), good.clone()], Config::default());
    assert_eq!(status(&app).await, StatusCode::OK);
    assert_eq!((broken.calls(), good.calls()), (1, 1));
}

#[tokio::test]
async fn retries_can_be_turned_off() {
    let backend = flaky(1, BackendError::Unavailable);
    let config = Config {
        max_retries: 0,
        ..Config::default()
    };
    let app = app_with(vec![backend.clone()], config);
    assert_eq!(status(&app).await, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(backend.calls(), 1);
}

#[tokio::test]
async fn nothing_is_retried_after_the_answer_started() {
    let backend = Arc::new(Flaky {
        failures: 1,
        error: BackendError::Unavailable,
        mid_stream: true,
        calls: AtomicU32::new(0),
    });
    let app = app_with(vec![backend.clone()], Config::default());
    let response = chat(&app, true, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let text = text_of(response).await;
    assert!(text.contains("backend_failure"), "{text}");
    assert_eq!(backend.calls(), 1);
}

#[tokio::test]
async fn a_refused_request_is_the_clients_fault() {
    let backend = flaky(u32::MAX, BackendError::Rejected);
    let app = app_with(vec![backend.clone()], Config::default());
    for _ in 0..5 {
        assert_eq!(status(&app).await, StatusCode::BAD_REQUEST);
    }
    // Not retried, and the worker was not put to rest.
    assert_eq!(backend.calls(), 5);
}

#[tokio::test]
async fn repeated_failures_rest_the_worker_and_it_comes_back() {
    let backend = flaky(3, BackendError::Protocol);
    let config = Config {
        breaker: Breaker {
            failures: 3,
            cooldown: Duration::from_millis(100),
        },
        ..Config::default()
    };
    let app = app_with(vec![backend.clone()], config);
    for _ in 0..3 {
        assert_eq!(status(&app).await, StatusCode::BAD_GATEWAY);
    }
    assert_eq!(status(&app).await, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(backend.calls(), 3);

    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(status(&app).await, StatusCode::OK);
    assert_eq!(status(&app).await, StatusCode::OK);
}

#[tokio::test]
async fn the_api_key_is_checked() {
    let key = "test-key-not-a-secret";
    let config = Config {
        api_key: Some(Secret::new(key)),
        ..Config::default()
    };
    let app = app_with(vec![Arc::new(EchoBackend::default())], config);
    assert_eq!(status(&app).await, StatusCode::UNAUTHORIZED);
    let wrong = chat(&app, false, Some("test-key-not-the-one")).await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(chat(&app, false, Some(key)).await.status(), StatusCode::OK);

    let health = Request::get("/health/live").body(Body::empty()).unwrap();
    assert_eq!(
        app.clone().oneshot(health).await.unwrap().status(),
        StatusCode::OK
    );
    let metrics = Request::get("/metrics").body(Body::empty()).unwrap();
    let metrics = app.oneshot(metrics).await.unwrap();
    assert_eq!(metrics.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn metrics_count_finished_requests() {
    let app = app_with(vec![Arc::new(EchoBackend::default())], Config::default());
    assert_eq!(status(&app).await, StatusCode::OK);
    let request = Request::get("/metrics").body(Body::empty()).unwrap();
    let text = text_of(app.oneshot(request).await.unwrap()).await;
    assert!(
        text.contains("infermesh_requests_total{outcome=\"succeeded\"} 1"),
        "{text}"
    );
    assert!(
        text.contains("infermesh_worker_usable{worker=\"0\"} 1"),
        "{text}"
    );
}

#[tokio::test]
async fn nothing_leaks_after_many_requests() {
    let config = Config {
        max_in_flight: Some(2),
        queue_size: 1000,
        ..Config::default()
    };
    let backends: Vec<Arc<dyn InferenceBackend>> = vec![
        Arc::new(EchoBackend::default()),
        Arc::new(EchoBackend::default()),
    ];
    let state = AppState::with_workers(backends, config);
    let app = router(state.clone());
    let tasks: Vec<_> = (0..300)
        .map(|number| {
            let app = app.clone();
            tokio::spawn(async move {
                let response = chat(&app, number % 3 == 0, None).await;
                assert_eq!(response.status(), StatusCode::OK);
                let mut body = response.into_body().into_data_stream();
                // Every second one leaves after the first piece.
                while body.next().await.is_some() && number % 2 == 0 {}
            })
        })
        .collect();
    for task in tasks {
        task.await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    for worker in 0..2 {
        assert_eq!(state.scheduler.active(worker), 0);
        assert_eq!(state.scheduler.outstanding(worker), 0.0);
    }
    assert_eq!(state.scheduler.queue_depth(), 0);
}
