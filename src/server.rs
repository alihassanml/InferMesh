//! HTTP routes. Axum types stay in this file and in `error.rs`.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Bytes,
    extract::{rejection::BytesRejection, DefaultBodyLimit, State},
    http::{header::CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::StreamExt;
use serde_json::json;

use crate::{
    api::{
        ChatCompletionRequest, ChatCompletionResponse, ChatMessage, Choice, ModelEntry, ModelList,
        Role,
    },
    backend::{BackendError, BackendEvent, HealthStatus, InferenceBackend},
    config::Config,
    envelope::{RequestEnvelope, RequestId},
    error::GatewayError,
    state::{Lifecycle, RequestState},
};

pub const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");

#[derive(Clone)]
pub struct AppState {
    pub backend: Arc<dyn InferenceBackend>,
    pub config: Arc<Config>,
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

async fn chat_completions(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let request_id = request_id_from(&headers);
    let mut lifecycle = Lifecycle::new(request_id.clone());

    let response = match complete(&state, &headers, body, &request_id, &mut lifecycle).await {
        Ok(completion) => {
            lifecycle.advance(RequestState::Succeeded);
            Json(completion).into_response()
        }
        Err(error) => {
            lifecycle.fail(&error);
            error.into_response_with_id(&request_id)
        }
    };
    with_request_id(response, &request_id)
}

async fn complete(
    state: &AppState,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
    request_id: &RequestId,
    lifecycle: &mut Lifecycle,
) -> Result<ChatCompletionResponse, GatewayError> {
    lifecycle.advance(RequestState::Validating);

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

    let envelope = RequestEnvelope::new(request_id.clone(), request, &state.config);
    // Stops backend work if this function ends early or the client goes away.
    let _cancel_on_exit = envelope.cancel.clone().drop_guard();

    tokio::time::timeout_at(envelope.deadline, run(state, &envelope, lifecycle))
        .await
        .map_err(|_| GatewayError::Timeout)?
}

async fn run(
    state: &AppState,
    envelope: &RequestEnvelope,
    lifecycle: &mut Lifecycle,
) -> Result<ChatCompletionResponse, GatewayError> {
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

    let mut stream = state
        .backend
        .generate(envelope.to_backend_request(), envelope.cancel.clone())
        .await
        .map_err(map_backend_error)?;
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

    Ok(ChatCompletionResponse {
        id: format!("chatcmpl-{}", envelope.id),
        object: "chat.completion",
        created: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs()),
        model: envelope.model.clone(),
        choices: vec![Choice {
            index: 0,
            message: ChatMessage {
                role: Role::Assistant,
                content,
            },
            finish_reason: finish_reason.as_str(),
        }],
    })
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
    if state.backend.health().await == HealthStatus::Healthy {
        Json(json!({ "status": "ready" })).into_response()
    } else {
        let request_id = RequestId::generate();
        let response = GatewayError::NoEligibleWorker.into_response_with_id(&request_id);
        with_request_id(response, &request_id)
    }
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
