//! OpenAI-compatible request and response types.
//!
//! Only fields that work from start to end are accepted. Unknown fields are
//! rejected, so the meaning of a request is never changed silently.

use serde::{Deserialize, Serialize};

use crate::{config::Config, error::GatewayError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatCompletionRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub stream: bool,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
}

impl ChatCompletionRequest {
    pub fn validate(&self, config: &Config) -> Result<(), GatewayError> {
        let invalid = |message: &str| Err(GatewayError::InvalidRequest(message.to_string()));

        if self.model.trim().is_empty() {
            return invalid("model must not be empty");
        }
        if self.messages.is_empty() {
            return invalid("messages must not be empty");
        }
        if self.stream {
            return invalid("stream=true is not supported yet");
        }
        if let Some(max_tokens) = self.max_tokens {
            if max_tokens == 0 || max_tokens > config.max_output_tokens {
                return Err(GatewayError::InvalidRequest(format!(
                    "max_tokens must be between 1 and {}",
                    config.max_output_tokens
                )));
            }
        }
        if let Some(temperature) = self.temperature {
            if !(0.0..=2.0).contains(&temperature) {
                return invalid("temperature must be between 0 and 2");
            }
        }
        if let Some(top_p) = self.top_p {
            if !(0.0..=1.0).contains(&top_p) {
                return invalid("top_p must be between 0 and 1");
            }
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct ChatCompletionResponse {
    pub id: String,
    pub object: &'static str,
    pub created: u64,
    pub model: String,
    pub choices: Vec<Choice>,
}

#[derive(Debug, Serialize)]
pub struct Choice {
    pub index: u32,
    pub message: ChatMessage,
    pub finish_reason: &'static str,
}

#[derive(Debug, Serialize)]
pub struct ModelList {
    pub object: &'static str,
    pub data: Vec<ModelEntry>,
}

#[derive(Debug, Serialize)]
pub struct ModelEntry {
    pub id: String,
    pub object: &'static str,
    pub owned_by: &'static str,
}
