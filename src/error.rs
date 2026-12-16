//! The public error format. Clients never see internal details.

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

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
}

impl GatewayError {
    pub fn status(&self) -> StatusCode {
        match self {
            Self::InvalidRequest(_) => StatusCode::BAD_REQUEST,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::UnsupportedMediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::ModelNotFound => StatusCode::NOT_FOUND,
            Self::NoEligibleWorker => StatusCode::SERVICE_UNAVAILABLE,
            Self::Timeout => StatusCode::GATEWAY_TIMEOUT,
            Self::Backend => StatusCode::BAD_GATEWAY,
        }
    }

    pub fn error_type(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) | Self::PayloadTooLarge | Self::UnsupportedMediaType => {
                "invalid_request_error"
            }
            Self::ModelNotFound => "not_found_error",
            Self::NoEligibleWorker => "service_unavailable",
            Self::Timeout => "timeout_error",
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
            Self::Backend => "backend_failure",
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
            Self::Backend => "The inference backend failed.",
        }
    }

    pub fn into_response_with_id(self, request_id: &RequestId) -> Response {
        let body = json!({
            "error": {
                "message": self.message(),
                "type": self.error_type(),
                "code": self.code(),
                "request_id": request_id.as_str(),
            }
        });
        (self.status(), Json(body)).into_response()
    }
}
