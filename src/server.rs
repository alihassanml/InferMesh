//! HTTP routes. Axum types stay in this file and in `error.rs`.

use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    body::{Body, Bytes},
    extract::{rejection::BytesRejection, DefaultBodyLimit, Request, State},
    http::{
        header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE},
        HeaderMap, HeaderName, HeaderValue, StatusCode,
    },
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::{stream, StreamExt};
use serde_json::json;
use tokio::time::{timeout_at, Instant};
use tokio_util::sync::CancellationToken;

use crate::{
    api::{
        ChatCompletionRequest, ChatCompletionResponse, ChatMessage, Choice, ModelEntry, ModelList,
        Role,
    },
    backend::{BackendError, BackendEvent, BackendStream, InferenceBackend},
    config::Config,
    envelope::{RequestEnvelope, RequestId},
    error::GatewayError,
    metrics::Metrics,
    scheduler::{jitter, AdmitError, JobSize, Permit, Scheduler},
    state::{Lifecycle, RequestState},
    stream::StreamJob,
    web,
};

pub const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");
/// First pause before a retry. It doubles each time.
const RETRY_BACKOFF: Duration = Duration::from_millis(100);

/// Time spent in the waiting line.
pub const QUEUE_WAIT_HEADER: HeaderName = HeaderName::from_static("x-queue-wait-ms");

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
    pub scheduler: Arc<Scheduler>,
    pub config: Arc<Config>,
    pub shutdown: Shutdown,
    pub metrics: Arc<Metrics>,
}

impl AppState {
    /// One worker.
    pub fn new(backend: Arc<dyn InferenceBackend>, config: Config) -> Self {
        Self::with_workers(vec![backend], config)
    }

    pub fn with_workers(backends: Vec<Arc<dyn InferenceBackend>>, config: Config) -> Self {
        let scheduler = Scheduler::with_settings(
            backends,
            config.slots_per_worker(),
            config.queue_size,
            config.policy.build(),
            config.costs,
        );
        scheduler.set_breaker(config.breaker);
        Self {
            scheduler,
            metrics: Arc::default(),
            config: Arc::new(config),
            shutdown: Shutdown::default(),
        }
    }
}

pub fn router(state: AppState) -> Router {
    let body_limit = DefaultBodyLimit::max(state.config.max_body_bytes);
    let protected = Router::new()
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/models", get(list_models))
        .route("/metrics", get(metrics))
        .route("/v1/status", get(status))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_key));
    Router::new()
        .merge(protected)
        // The page holds no data: it asks for it with the key.
        .merge(web::routes())
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .layer(body_limit)
        .with_state(state)
}

async fn require_key(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if let Some(key) = &state.config.api_key {
        let allowed = request
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.as_bytes().strip_prefix(b"Bearer "))
            .is_some_and(|given| key.matches(given));
        if !allowed {
            let request_id = request_id_from(request.headers());
            let response = GatewayError::Unauthorized.into_response_with_id(&request_id);
            return with_request_id(response, &request_id);
        }
    }
    next.run(request).await
}

async fn metrics(State(state): State<AppState>) -> Response {
    let text = state
        .metrics
        .render(state.scheduler.queue_depth(), &state.scheduler.snapshot());
    ([(CONTENT_TYPE, "text/plain; version=0.0.4")], text).into_response()
}

/// What the web page shows. No prompts and no answers.
async fn status(State(state): State<AppState>) -> Response {
    state.scheduler.ensure_checked().await;
    let workers: Vec<_> = state
        .scheduler
        .snapshot()
        .iter()
        .map(|worker| {
            json!({
                "usable": worker.usable,
                "active": worker.active,
                "outstanding_tokens": worker.outstanding.round(),
            })
        })
        .collect();
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "policy": state.config.policy.build().name(),
        "backend": format!("{:?}", state.config.backend).to_lowercase(),
        "slots_per_worker": state.config.slots_per_worker(),
        "queue_depth": state.scheduler.queue_depth(),
        "queue_size": state.config.queue_size,
        "workers": workers,
        "totals": state.metrics.summary(),
    }))
    .into_response()
}

/// What the backend gave for one request.
enum Answer {
    Whole(ChatCompletionResponse, Duration),
    /// The first event has arrived; the rest is still to come.
    Started(BackendEvent, BackendStream, Permit, Duration),
}

async fn chat_completions(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let request_id = request_id_from(&headers);
    // If the client goes away, this function is dropped and `lifecycle` records
    // a cancellation.
    let mut lifecycle = Lifecycle::new(request_id.clone()).with_metrics(state.metrics.clone());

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
                Ok(Answer::Whole(completion, queue_wait)) => {
                    lifecycle.advance(RequestState::Succeeded);
                    with_queue_wait(Json(completion).into_response(), queue_wait)
                }
                Ok(Answer::Started(first, rest, permit, queue_wait)) => {
                    let job = StreamJob {
                        request_id: request_id.clone(),
                        model: envelope.model,
                        created: unix_seconds(),
                        deadline: envelope.deadline,
                        idle_timeout: state.config.idle_timeout,
                        abort: state.shutdown.abort.clone(),
                        lifecycle,
                        cancel_on_exit,
                        permit,
                    };
                    let response = (
                        [
                            (CONTENT_TYPE, "text/event-stream"),
                            (CACHE_CONTROL, "no-cache"),
                        ],
                        Body::from_stream(job.spawn(first, rest)),
                    )
                        .into_response();
                    with_queue_wait(response, queue_wait)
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

/// Why one try at a worker failed.
struct Failure {
    error: GatewayError,
    /// Worth trying again.
    transient: bool,
    /// The worker's fault, for the circuit breaker.
    counts: bool,
}

fn backend_failure(error: BackendError) -> Failure {
    Failure {
        transient: error == BackendError::Unavailable,
        counts: error != BackendError::Rejected,
        error: map_backend_error(error),
    }
}

/// Calls the worker and waits for the first event. Nothing has been sent to the
/// client yet, so a failure here can still be retried.
async fn call(
    state: &AppState,
    envelope: &RequestEnvelope,
    permit: &Permit,
) -> Result<(BackendEvent, BackendStream), Failure> {
    let backend = permit.backend();
    let first_event = async {
        let mut rest = backend
            .generate(envelope.to_backend_request(), envelope.cancel.clone())
            .await
            .map_err(backend_failure)?;
        let first = rest
            .next()
            .await
            .ok_or_else(|| backend_failure(BackendError::Protocol))?
            .map_err(backend_failure)?;
        Ok::<_, Failure>((first, rest))
    };
    if !envelope.stream {
        return first_event.await;
    }
    let first_by = envelope
        .deadline
        .min(Instant::now() + state.config.first_token_timeout);
    match timeout_at(first_by, first_event).await {
        Ok(result) => result,
        // Not retried: a second slow generation would only add load.
        Err(_) => Err(Failure {
            error: GatewayError::Timeout,
            transient: false,
            counts: true,
        }),
    }
}

async fn run(
    state: &AppState,
    envelope: &RequestEnvelope,
    lifecycle: &mut Lifecycle,
) -> Result<Answer, GatewayError> {
    state.scheduler.ensure_checked().await;
    lifecycle.advance(RequestState::Admitted);
    let size = JobSize {
        input_tokens: envelope.input_token_estimate,
        max_output_tokens: envelope.max_output_tokens,
    };
    let arrived = Instant::now();
    let mut retries = 0;
    let mut avoid = None;
    let (permit, queue_wait, first, rest) = loop {
        let ticket = state
            .scheduler
            .enqueue_avoiding(&envelope.model, size, avoid)
            .map_err(map_admit_error)?;
        lifecycle.advance(RequestState::Queued);
        let permit = ticket
            .wait(state.config.queue_wait_timeout)
            .await
            .map_err(map_admit_error)?;
        lifecycle.advance(RequestState::Dispatched);
        let queue_wait = arrived.elapsed();
        tracing::info!(
            request_id = %envelope.id,
            worker = permit.worker(),
            queue_wait_ms = queue_wait.as_millis(),
            "request dispatched"
        );

        match call(state, envelope, &permit).await {
            Ok((first, rest)) => break (permit, queue_wait, first, rest),
            Err(failure) => {
                if failure.counts {
                    permit.failed();
                }
                if !failure.transient || retries >= state.config.max_retries {
                    return Err(failure.error);
                }
                retries += 1;
                avoid = Some(permit.worker());
                drop(permit);
                state.metrics.retried();
                tracing::warn!(request_id = %envelope.id, retries, "trying again");
                let pause = RETRY_BACKOFF * 2_u32.pow(retries - 1);
                tokio::time::sleep(pause + jitter(pause)).await;
            }
        }
    };
    state.metrics.queue_wait.observe(queue_wait);
    lifecycle.advance(RequestState::Streaming);

    if envelope.stream {
        state.metrics.first_token.observe(arrived.elapsed());
        return Ok(Answer::Started(first, rest, permit, queue_wait));
    }

    let mut events = stream::iter([Ok(first)]).chain(rest);
    let mut content = String::new();
    let mut finish_reason = None;
    while let Some(event) = events.next().await {
        match event {
            Ok(BackendEvent::Delta(text)) => content.push_str(&text),
            Ok(BackendEvent::Done(reason)) => {
                finish_reason = Some(reason);
                break;
            }
            Err(error) => {
                permit.failed();
                return Err(map_backend_error(error));
            }
        }
    }
    let Some(finish_reason) = finish_reason else {
        permit.failed();
        return Err(GatewayError::Backend);
    };
    // Whole answers give no timing, and the length is only an estimate.
    permit.succeeded((content.chars().count() as u64).div_ceil(4), None);

    let completion = ChatCompletionResponse {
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
    };
    Ok(Answer::Whole(completion, queue_wait))
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

async fn list_models(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let request_id = request_id_from(&headers);
    state.scheduler.ensure_checked().await;
    let response = Json(ModelList {
        object: "list",
        data: state
            .scheduler
            .models()
            .into_iter()
            .map(|id| ModelEntry {
                id,
                object: "model",
                owned_by: "infermesh",
            })
            .collect(),
    })
    .into_response();
    with_request_id(response, &request_id)
}

async fn live() -> Response {
    Json(json!({ "status": "alive" })).into_response()
}

async fn ready(State(state): State<AppState>) -> Response {
    state.scheduler.ensure_checked().await;
    let problem = if state.shutdown.draining.is_cancelled() {
        GatewayError::ShuttingDown
    } else if !state.scheduler.has_healthy_worker() {
        GatewayError::NoEligibleWorker
    } else {
        return Json(json!({ "status": "ready" })).into_response();
    };
    let request_id = RequestId::generate();
    let response = problem.into_response_with_id(&request_id);
    with_request_id(response, &request_id)
}

fn with_queue_wait(mut response: Response, wait: Duration) -> Response {
    let millis = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
    response
        .headers_mut()
        .insert(QUEUE_WAIT_HEADER, HeaderValue::from(millis));
    response
}

fn map_admit_error(error: AdmitError) -> GatewayError {
    match error {
        AdmitError::ModelNotFound => GatewayError::ModelNotFound,
        AdmitError::NoEligibleWorker => GatewayError::NoEligibleWorker,
        AdmitError::QueueFull => GatewayError::QueueFull,
        AdmitError::QueueTimeout => GatewayError::QueueTimeout,
    }
}

fn map_backend_error(error: BackendError) -> GatewayError {
    match error {
        BackendError::Unavailable => GatewayError::NoEligibleWorker,
        BackendError::Protocol => GatewayError::Backend,
        BackendError::Rejected => {
            GatewayError::InvalidRequest("The model server refused the request.".to_string())
        }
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
