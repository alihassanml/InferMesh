//! A fake backend that repeats the last user message. It needs no model.
//!
//! It tests the gateway only. It must not be used to compare policies.

use std::time::Duration;

use async_trait::async_trait;
use futures_util::stream;
use tokio_util::sync::CancellationToken;

use super::{
    BackendCapabilities, BackendError, BackendEvent, BackendRequest, BackendStream, FinishReason,
    HealthStatus, InferenceBackend, ModelDescriptor,
};
use crate::api::Role;

pub const ECHO_MODEL: &str = "echo";

#[derive(Debug, Clone)]
pub struct EchoBackend {
    pub healthy: bool,
    /// Wait before answering. Used to test timeouts.
    pub delay: Duration,
}

impl Default for EchoBackend {
    fn default() -> Self {
        Self {
            healthy: true,
            delay: Duration::ZERO,
        }
    }
}

#[async_trait]
impl InferenceBackend for EchoBackend {
    async fn health(&self) -> HealthStatus {
        if self.healthy {
            HealthStatus::Healthy
        } else {
            HealthStatus::Unhealthy
        }
    }

    async fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            streaming: true,
            cancellation: true,
        }
    }

    async fn models(&self) -> Result<Vec<ModelDescriptor>, BackendError> {
        Ok(vec![ModelDescriptor {
            id: ECHO_MODEL.to_string(),
        }])
    }

    async fn generate(
        &self,
        request: BackendRequest,
        cancel: CancellationToken,
    ) -> Result<BackendStream, BackendError> {
        if !self.healthy {
            return Err(BackendError::Unavailable);
        }
        tokio::select! {
            _ = cancel.cancelled() => return Err(BackendError::Unavailable),
            _ = tokio::time::sleep(self.delay) => {}
        }

        let text = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map(|m| m.content.as_str())
            .unwrap_or_default();

        // One word counts as one "token" here.
        let limit = request.max_output_tokens as usize;
        let mut words = text.split_inclusive(' ');
        let mut events: Vec<Result<BackendEvent, BackendError>> = words
            .by_ref()
            .take(limit)
            .map(|word| Ok(BackendEvent::Delta(word.to_string())))
            .collect();
        let reason = if words.next().is_some() {
            FinishReason::Length
        } else {
            FinishReason::Stop
        };
        events.push(Ok(BackendEvent::Done(reason)));

        Ok(Box::pin(stream::iter(events)))
    }
}
