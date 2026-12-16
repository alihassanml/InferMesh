//! The internal form of an accepted request.

use std::fmt;

use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    api::{ChatCompletionRequest, ChatMessage},
    backend::BackendRequest,
    config::Config,
};

const MAX_CLIENT_ID_LEN: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestId(String);

impl RequestId {
    pub fn generate() -> Self {
        Self(format!("req_{}", Uuid::new_v4().simple()))
    }

    /// Accepts a client's ID only if it is short and safe to put in logs.
    pub fn from_client(value: &str) -> Option<Self> {
        let safe = !value.is_empty()
            && value.len() <= MAX_CLIENT_ID_LEN
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        safe.then(|| Self(value.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// No `Debug` on purpose: prompt text must not reach the logs by accident.
pub struct RequestEnvelope {
    pub id: RequestId,
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub max_output_tokens: u32,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub stream: bool,
    /// An estimate (characters / 4), not a real token count.
    pub input_token_estimate: u64,
    pub deadline: Instant,
    pub cancel: CancellationToken,
}

impl RequestEnvelope {
    /// Call only after `ChatCompletionRequest::validate` has passed.
    pub fn new(id: RequestId, request: ChatCompletionRequest, config: &Config) -> Self {
        let input_token_estimate = estimate_tokens(&request.messages);
        Self {
            id,
            model: request.model,
            max_output_tokens: request.max_tokens.unwrap_or(config.default_max_tokens),
            temperature: request.temperature,
            top_p: request.top_p,
            stream: request.stream,
            messages: request.messages,
            input_token_estimate,
            deadline: Instant::now() + config.request_timeout,
            cancel: CancellationToken::new(),
        }
    }

    pub fn to_backend_request(&self) -> BackendRequest {
        BackendRequest {
            model: self.model.clone(),
            messages: self.messages.clone(),
            max_output_tokens: self.max_output_tokens,
            temperature: self.temperature,
            top_p: self.top_p,
            stream: self.stream,
        }
    }
}

fn estimate_tokens(messages: &[ChatMessage]) -> u64 {
    let characters: usize = messages.iter().map(|m| m.content.chars().count()).sum();
    (characters as u64).div_ceil(4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Role;

    #[test]
    fn unsafe_client_ids_are_not_used() {
        assert!(RequestId::from_client("abc-123_X").is_some());
        assert!(RequestId::from_client("").is_none());
        assert!(RequestId::from_client("has space").is_none());
        assert!(RequestId::from_client(&"a".repeat(129)).is_none());
    }

    #[test]
    fn token_estimate_rounds_up() {
        let messages = [ChatMessage {
            role: Role::User,
            content: "12345".into(),
        }];
        assert_eq!(estimate_tokens(&messages), 2);
    }
}
