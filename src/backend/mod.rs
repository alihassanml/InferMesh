//! The interface every model backend must follow. The gateway depends on this,
//! not on one model server.

pub mod echo;
pub mod openai;

use std::pin::Pin;

use async_trait::async_trait;
use futures_util::Stream;
use tokio_util::sync::CancellationToken;

use crate::api::ChatMessage;

#[derive(Clone)]
pub struct BackendRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub max_output_tokens: u32,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    /// Ask the server to send the answer piece by piece.
    pub stream: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishReason {
    Stop,
    Length,
}

impl FinishReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Length => "length",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendEvent {
    /// A piece of the answer.
    Delta(String),
    /// The answer is complete. A stream that ends without this has failed.
    Done(FinishReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendError {
    /// Could not be reached or is busy. Safe to try again.
    Unavailable,
    /// Failed, or answered with something unexpected.
    Protocol,
    /// The server says the request itself is wrong.
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthStatus {
    Healthy,
    Unhealthy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendCapabilities {
    pub streaming: bool,
    pub cancellation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelDescriptor {
    pub id: String,
}

pub type BackendStream = Pin<Box<dyn Stream<Item = Result<BackendEvent, BackendError>> + Send>>;

#[async_trait]
pub trait InferenceBackend: Send + Sync {
    async fn health(&self) -> HealthStatus;
    async fn capabilities(&self) -> BackendCapabilities;
    async fn models(&self) -> Result<Vec<ModelDescriptor>, BackendError>;
    async fn generate(
        &self,
        request: BackendRequest,
        cancel: CancellationToken,
    ) -> Result<BackendStream, BackendError>;
}
