//! The public error format. Clients never see internal details.

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

use crate::envelope::RequestId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewayError {
    InvalidRequest(String),
    PayloadTooLarge,
    UnsupportedMediaType,
    ModelNotFound,
    NoEligibleWorker,
    Timeout,
    Backend,
    ShuttingDown,
    QueueFull,
    QueueTimeout,
    Unauthorized,
}

impl GatewayError {
    pub fn status(&self) -> StatusCode {
        match self {
            Self::InvalidRequest(_) => StatusCode::BAD_REQUEST,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::UnsupportedMediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::ModelNotFound => StatusCode::NOT_FOUND,
            Self::NoEligibleWorker | Self::ShuttingDown | Self::QueueFull | Self::QueueTimeout => {
                StatusCode::SERVICE_UNAVAILABLE
            }
            Self::Timeout => StatusCode::GATEWAY_TIMEOUT,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::Backend => StatusCode::BAD_GATEWAY,
        }
    }

    pub fn error_type(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) | Self::PayloadTooLarge | Self::UnsupportedMediaType => {
                "invalid_request_error"
            }
            Self::ModelNotFound => "not_found_error",
            Self::NoEligibleWorker | Self::ShuttingDown | Self::QueueFull | Self::QueueTimeout => {
                "service_unavailable"
            }
            Self::Timeout => "timeout_error",
            Self::Unauthorized => "authentication_error",
            Self::Backend => "backend_error",
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) => "invalid_request",
            Self::PayloadTooLarge => "payload_too_large",
            Self::UnsupportedMediaType => "unsupported_media_type",
            Self::ModelNotFound => "model_not_found",
            Self::NoEligibleWorker => "no_eligible_worker",
            Self::Timeout => "request_timeout",
            Self::Unauthorized => "invalid_api_key",
            Self::Backend => "backend_failure",
            Self::ShuttingDown => "shutting_down",
            Self::QueueFull => "queue_full",
            Self::QueueTimeout => "queue_timeout",
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::InvalidRequest(message) => message,
            Self::PayloadTooLarge => "The request body is too large.",
            Self::UnsupportedMediaType => "Content-Type must be application/json.",
            Self::ModelNotFound => "The requested model is not available.",
            Self::NoEligibleWorker => "No healthy worker is available for the requested model.",
            Self::Timeout => "The request took too long.",
            Self::Unauthorized => "A valid API key is required.",
            Self::Backend => "The inference backend failed.",
            Self::ShuttingDown => "The server is shutting down.",
            Self::QueueFull => "The waiting line is full. Try again later.",
            Self::QueueTimeout => "The request waited too long. Try again later.",
        }
    }

    /// The public error object, also used inside a stream.
    pub fn body(&self, request_id: &RequestId) -> Value {
        json!({
            "error": {
                "message": self.message(),
                "type": self.error_type(),
                "code": self.code(),
                "request_id": request_id.as_str(),
            }
        })
    }

    pub fn into_response_with_id(self, request_id: &RequestId) -> Response {
        (self.status(), Json(self.body(request_id))).into_response()
    }
}
