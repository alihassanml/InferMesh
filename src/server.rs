//! HTTP routes. Axum types stay in this file and in `error.rs`.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::{Body, Bytes},
    extract::{rejection::BytesRejection, DefaultBodyLimit, State},
    http::{
        header::{CACHE_CONTROL, CONTENT_TYPE},
        HeaderMap, HeaderName, HeaderValue, StatusCode,
    },
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::StreamExt;
use serde_json::json;
use tokio::time::{timeout_at, Instant};
use tokio_util::sync::CancellationToken;

use crate::{
    api::{
        ChatCompletionRequest, ChatCompletionResponse, ChatMessage, Choice, ModelEntry, ModelList,
        Role,
    },
    backend::{BackendError, BackendEvent, BackendStream, HealthStatus, InferenceBackend},
    config::Config,
    envelope::{RequestEnvelope, RequestId},
    error::GatewayError,
    state::{Lifecycle, RequestState},
    stream::StreamJob,
};

pub const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");

/// The two steps of stopping the server.
#[derive(Clone, Default)]
pub struct Shutdown {
    /// Take no new requests.
    pub draining: CancellationToken,
    /// Stop the requests that are still running.
    pub abort: CancellationToken,
}

#[derive(Clone)]
pub struct AppState {
    pub backend: Arc<dyn InferenceBackend>,
    pub config: Arc<Config>,
    pub shutdown: Shutdown,
}

impl AppState {
    pub fn new(backend: Arc<dyn InferenceBackend>, config: Config) -> Self {
        Self {
            backend,
            config: Arc::new(config),
            shutdown: Shutdown::default(),
        }
    }
}

pub fn router(state: AppState) -> Router {
    let body_limit = DefaultBodyLimit::max(state.config.max_body_bytes);
    Router::new()
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/models", get(list_models))
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .layer(body_limit)
        .with_state(state)
}

/// What the backend gave for one request.
enum Answer {
    Whole(ChatCompletionResponse),
    /// The first event has arrived; the rest is still to come.
    Started(BackendEvent, BackendStream),
}

async fn chat_completions(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let request_id = request_id_from(&headers);
    // If the client goes away, this function is dropped and `lifecycle` records
    // a cancellation.
    let mut lifecycle = Lifecycle::new(request_id.clone());

    let response = match prepare(&state, &headers, body, &request_id, &mut lifecycle) {
        Ok(envelope) => {
            // Stops backend work when the request ends, however it ends.
            let cancel_on_exit = envelope.cancel.clone().drop_guard();
            let answer = tokio::select! {
                biased;
                _ = state.shutdown.abort.cancelled() => Err(GatewayError::ShuttingDown),
                result = timeout_at(envelope.deadline, run(&state, &envelope, &mut lifecycle)) => {
                    result.unwrap_or(Err(GatewayError::Timeout))
                }
            };
            match answer {
                Ok(Answer::Whole(completion)) => {
                    lifecycle.advance(RequestState::Succeeded);
                    Json(completion).into_response()
                }
                Ok(Answer::Started(first, rest)) => {
                    let job = StreamJob {
                        request_id: request_id.clone(),
                        model: envelope.model,
                        created: unix_seconds(),
                        deadline: envelope.deadline,
                        idle_timeout: state.config.idle_timeout,
                        abort: state.shutdown.abort.clone(),
                        lifecycle,
                        cancel_on_exit,
                    };
                    (
                        [
                            (CONTENT_TYPE, "text/event-stream"),
                            (CACHE_CONTROL, "no-cache"),
                        ],
                        Body::from_stream(job.spawn(first, rest)),
                    )
                        .into_response()
                }
                Err(error) => {
                    lifecycle.fail(&error);
                    error.into_response_with_id(&request_id)
                }
            }
        }
        Err(error) => {
            lifecycle.fail(&error);
            error.into_response_with_id(&request_id)
        }
    };
    with_request_id(response, &request_id)
}

/// Checks the request and turns it into the internal form.
fn prepare(
    state: &AppState,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
    request_id: &RequestId,
    lifecycle: &mut Lifecycle,
) -> Result<RequestEnvelope, GatewayError> {
    lifecycle.advance(RequestState::Validating);

    if state.shutdown.draining.is_cancelled() {
        return Err(GatewayError::ShuttingDown);
    }
    let is_json = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    if !is_json {
        return Err(GatewayError::UnsupportedMediaType);
    }

    let body = body.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            GatewayError::PayloadTooLarge
        } else {
            GatewayError::InvalidRequest("could not read the request body".to_string())
        }
    })?;
    let request: ChatCompletionRequest = serde_json::from_slice(&body)
        .map_err(|error| GatewayError::InvalidRequest(error.to_string()))?;
    request.validate(&state.config)?;

    Ok(RequestEnvelope::new(
        request_id.clone(),
        request,
        &state.config,
    ))
}

async fn run(
    state: &AppState,
    envelope: &RequestEnvelope,
    lifecycle: &mut Lifecycle,
) -> Result<Answer, GatewayError> {
    let models = state.backend.models().await.map_err(map_backend_error)?;
    if !models.iter().any(|model| model.id == envelope.model) {
        return Err(GatewayError::ModelNotFound);
    }
    if state.backend.health().await != HealthStatus::Healthy {
        return Err(GatewayError::NoEligibleWorker);
    }

    // There is no real queue yet (phase 4), so a request passes straight through.
    lifecycle.advance(RequestState::Admitted);
    lifecycle.advance(RequestState::Queued);
    lifecycle.advance(RequestState::Dispatched);

    let generate = state
        .backend
        .generate(envelope.to_backend_request(), envelope.cancel.clone());

    if envelope.stream {
        // Wait for the first event before sending the status line, so that a
        // failure here still gets a proper HTTP error.
        let first_by = envelope
            .deadline
            .min(Instant::now() + state.config.first_token_timeout);
        let (first, rest) = timeout_at(first_by, async {
            let mut stream = generate.await.map_err(map_backend_error)?;
            let first = stream
                .next()
                .await
                .ok_or(GatewayError::Backend)?
                .map_err(map_backend_error)?;
            Ok::<_, GatewayError>((first, stream))
        })
        .await
        .map_err(|_| GatewayError::Timeout)??;
        lifecycle.advance(RequestState::Streaming);
        return Ok(Answer::Started(first, rest));
    }

    let mut stream = generate.await.map_err(map_backend_error)?;
    lifecycle.advance(RequestState::Streaming);

    let mut content = String::new();
    let mut finish_reason = None;
    while let Some(event) = stream.next().await {
        match event.map_err(map_backend_error)? {
            BackendEvent::Delta(text) => content.push_str(&text),
            BackendEvent::Done(reason) => {
                finish_reason = Some(reason);
                break;
            }
        }
    }
    let finish_reason = finish_reason.ok_or(GatewayError::Backend)?;

    Ok(Answer::Whole(ChatCompletionResponse {
        id: format!("chatcmpl-{}", envelope.id),
        object: "chat.completion",
        created: unix_seconds(),
        model: envelope.model.clone(),
        choices: vec![Choice {
            index: 0,
            message: ChatMessage {
                role: Role::Assistant,
                content,
            },
            finish_reason: finish_reason.as_str(),
        }],
    }))
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

async fn list_models(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let request_id = request_id_from(&headers);
    let response = match state.backend.models().await {
        Ok(models) => Json(ModelList {
            object: "list",
            data: models
                .into_iter()
                .map(|model| ModelEntry {
                    id: model.id,
                    object: "model",
                    owned_by: "infermesh",
                })
                .collect(),
        })
        .into_response(),
        Err(error) => map_backend_error(error).into_response_with_id(&request_id),
    };
    with_request_id(response, &request_id)
}

async fn live() -> Response {
    Json(json!({ "status": "alive" })).into_response()
}

async fn ready(State(state): State<AppState>) -> Response {
    let problem = if state.shutdown.draining.is_cancelled() {
        GatewayError::ShuttingDown
    } else if state.backend.health().await != HealthStatus::Healthy {
        GatewayError::NoEligibleWorker
    } else {
        return Json(json!({ "status": "ready" })).into_response();
    };
    let request_id = RequestId::generate();
    let response = problem.into_response_with_id(&request_id);
    with_request_id(response, &request_id)
}

fn map_backend_error(error: BackendError) -> GatewayError {
    match error {
        BackendError::Unavailable => GatewayError::NoEligibleWorker,
        BackendError::Protocol => GatewayError::Backend,
    }
}

fn request_id_from(headers: &HeaderMap) -> RequestId {
    headers
        .get(&REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(RequestId::from_client)
        .unwrap_or_else(RequestId::generate)
}

fn with_request_id(mut response: Response, request_id: &RequestId) -> Response {
    if let Ok(value) = HeaderValue::from_str(request_id.as_str()) {
        response.headers_mut().insert(REQUEST_ID_HEADER, value);
    }
    response
}
