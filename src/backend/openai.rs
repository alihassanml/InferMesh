//! Adapter for a server with an OpenAI-compatible API, such as Ollama.
//!
//! Phase 2 asks for the whole answer at once. Streaming comes in phase 3.

use std::time::Duration;

use async_trait::async_trait;
use futures_util::stream;
use reqwest::{redirect::Policy, Client};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::{
    BackendCapabilities, BackendError, BackendEvent, BackendRequest, BackendStream, FinishReason,
    HealthStatus, InferenceBackend, ModelDescriptor,
};
use crate::api::ChatMessage;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// For quick calls such as the model list. Generation uses the request deadline.
const QUICK_TIMEOUT: Duration = Duration::from_secs(5);

pub struct OpenAiBackend {
    client: Client,
    base_url: String,
    model: String,
    reasoning_effort: String,
}

#[derive(Serialize)]
struct ChatBody {
    model: String,
    messages: Vec<ChatMessage>,
    stream: bool,
    max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top_p: Option<f32>,
    reasoning_effort: String,
}

#[derive(Deserialize)]
struct ChatReply {
    choices: Vec<ReplyChoice>,
}

#[derive(Deserialize)]
struct ReplyChoice {
    message: ReplyMessage,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct ReplyMessage {
    content: String,
}

#[derive(Deserialize)]
struct ModelsReply {
    data: Vec<ModelReply>,
}

#[derive(Deserialize)]
struct ModelReply {
    id: String,
}

impl OpenAiBackend {
    pub fn new(
        base_url: &str,
        model: &str,
        reasoning_effort: &str,
    ) -> Result<Self, reqwest::Error> {
        // No proxy and no redirects: prompts go only to the configured server.
        let client = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(Policy::none())
            .no_proxy()
            .build()?;
        Ok(Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            model: model.to_string(),
            reasoning_effort: reasoning_effort.to_string(),
        })
    }

    async fn served_models(&self) -> Result<ModelsReply, BackendError> {
        let response = self
            .client
            .get(format!("{}/v1/models", self.base_url))
            .timeout(QUICK_TIMEOUT)
            .send()
            .await
            .map_err(|_| BackendError::Unavailable)?;
        if !response.status().is_success() {
            return Err(BackendError::Unavailable);
        }
        response.json().await.map_err(|_| BackendError::Protocol)
    }

    async fn chat(&self, request: BackendRequest) -> Result<ReplyChoice, BackendError> {
        let body = ChatBody {
            model: request.model,
            messages: request.messages,
            stream: false,
            max_tokens: request.max_output_tokens,
            temperature: request.temperature,
            top_p: request.top_p,
            reasoning_effort: self.reasoning_effort.clone(),
        };
        let response = self
            .client
            .post(format!("{}/v1/chat/completions", self.base_url))
            .json(&body)
            .send()
            .await
            .map_err(|error| {
                if error.is_connect() {
                    BackendError::Unavailable
                } else {
                    BackendError::Protocol
                }
            })?;
        let status = response.status();
        if !status.is_success() {
            // The body is not logged: it could repeat the prompt.
            tracing::warn!(%status, "backend refused the request");
            return Err(BackendError::Protocol);
        }
        let reply: ChatReply = response.json().await.map_err(|_| BackendError::Protocol)?;
        reply
            .choices
            .into_iter()
            .next()
            .ok_or(BackendError::Protocol)
    }
}

#[async_trait]
impl InferenceBackend for OpenAiBackend {
    async fn health(&self) -> HealthStatus {
        match self.models().await {
            Ok(models) if !models.is_empty() => HealthStatus::Healthy,
            _ => HealthStatus::Unhealthy,
        }
    }

    async fn capabilities(&self) -> BackendCapabilities {
        // Cancelling closes the connection. It is not yet verified that the
        // server then stops generating.
        BackendCapabilities {
            streaming: false,
            cancellation: false,
        }
    }

    async fn models(&self) -> Result<Vec<ModelDescriptor>, BackendError> {
        Ok(self
            .served_models()
            .await?
            .data
            .into_iter()
            .filter(|model| model.id == self.model)
            .map(|model| ModelDescriptor { id: model.id })
            .collect())
    }

    async fn generate(
        &self,
        request: BackendRequest,
        cancel: CancellationToken,
    ) -> Result<BackendStream, BackendError> {
        let choice = tokio::select! {
            _ = cancel.cancelled() => return Err(BackendError::Unavailable),
            choice = self.chat(request) => choice?,
        };
        let reason = match choice.finish_reason.as_deref() {
            Some("stop") => FinishReason::Stop,
            Some("length") => FinishReason::Length,
            _ => return Err(BackendError::Protocol),
        };
        Ok(Box::pin(stream::iter([
            Ok(BackendEvent::Delta(choice.message.content)),
            Ok(BackendEvent::Done(reason)),
        ])))
    }
}
