//! Adapter for a server with an OpenAI-compatible API, such as Ollama.
//!
//! An answer can come whole, or piece by piece as server-sent events.

use std::{collections::VecDeque, time::Duration};

use async_trait::async_trait;
use futures_util::{stream, Stream, StreamExt};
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
/// Longest single line accepted from a stream.
const MAX_LINE_BYTES: usize = 1024 * 1024;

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

    async fn post_chat(&self, request: BackendRequest) -> Result<reqwest::Response, BackendError> {
        let body = ChatBody {
            model: request.model,
            messages: request.messages,
            stream: request.stream,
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
                // The request did not get an answer at all.
                if error.is_connect() || error.is_request() {
                    BackendError::Unavailable
                } else {
                    BackendError::Protocol
                }
            })?;
        let status = response.status();
        if !status.is_success() {
            // The body is not logged: it could repeat the prompt.
            tracing::warn!(%status, "backend refused the request");
            return Err(match status.as_u16() {
                429 | 502 | 503 | 504 => BackendError::Unavailable,
                400..=499 => BackendError::Rejected,
                _ => BackendError::Protocol,
            });
        }
        Ok(response)
    }

    async fn generate_whole(&self, request: BackendRequest) -> Result<BackendStream, BackendError> {
        let response = self.post_chat(request).await?;
        let reply: ChatReply = response.json().await.map_err(|_| BackendError::Protocol)?;
        let choice = reply
            .choices
            .into_iter()
            .next()
            .ok_or(BackendError::Protocol)?;
        let reason = finish_reason(choice.finish_reason.as_deref())?;
        Ok(Box::pin(stream::iter([
            Ok(BackendEvent::Delta(choice.message.content)),
            Ok(BackendEvent::Done(reason)),
        ])))
    }
}

fn finish_reason(value: Option<&str>) -> Result<FinishReason, BackendError> {
    match value {
        Some("stop") => Ok(FinishReason::Stop),
        Some("length") => Ok(FinishReason::Length),
        _ => Err(BackendError::Protocol),
    }
}

#[derive(Deserialize)]
struct StreamChunk {
    choices: Vec<StreamChoice>,
}

#[derive(Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: StreamDelta,
    finish_reason: Option<String>,
}

#[derive(Default, Deserialize)]
struct StreamDelta {
    content: Option<String>,
}

/// Turns raw bytes into events. A line may arrive split across many pieces.
#[derive(Default)]
struct SseParser {
    buffer: Vec<u8>,
}

impl SseParser {
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<BackendEvent>, BackendError> {
        self.buffer.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(end) = self.buffer.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=end).collect();
            let Some(data) = line.trim_ascii().strip_prefix(b"data:") else {
                continue;
            };
            let data = data.trim_ascii();
            if data == b"[DONE]" {
                continue;
            }
            let chunk: StreamChunk =
                serde_json::from_slice(data).map_err(|_| BackendError::Protocol)?;
            let Some(choice) = chunk.choices.into_iter().next() else {
                continue;
            };
            // Empty pieces are kept: they show the server is still working,
            // for example while the model is thinking.
            events.push(BackendEvent::Delta(
                choice.delta.content.unwrap_or_default(),
            ));
            if let Some(reason) = choice.finish_reason.as_deref() {
                events.push(BackendEvent::Done(finish_reason(Some(reason))?));
            }
        }
        if self.buffer.len() > MAX_LINE_BYTES {
            return Err(BackendError::Protocol);
        }
        Ok(events)
    }
}

/// Reads from the server only when the next event is asked for.
fn event_stream<S, B, E>(bytes: S) -> BackendStream
where
    S: Stream<Item = Result<B, E>> + Send + 'static,
    B: AsRef<[u8]> + Send + 'static,
    E: Send + 'static,
{
    let start = (
        Box::pin(bytes),
        SseParser::default(),
        VecDeque::new(),
        false,
    );
    Box::pin(stream::unfold(
        start,
        |(mut bytes, mut parser, mut ready, mut failed)| async move {
            loop {
                if let Some(event) = ready.pop_front() {
                    return Some((Ok(event), (bytes, parser, ready, failed)));
                }
                if failed {
                    return None;
                }
                let parsed = match bytes.next().await? {
                    Ok(piece) => parser.push(piece.as_ref()),
                    Err(_) => Err(BackendError::Protocol),
                };
                match parsed {
                    Ok(events) => ready.extend(events),
                    Err(error) => {
                        failed = true;
                        return Some((Err(error), (bytes, parser, ready, failed)));
                    }
                }
            }
        },
    ))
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
        // Cancelling closes the connection. Ollama 0.34.1 then stops generating
        // (checked 16 December 2026). Other servers are not checked.
        BackendCapabilities {
            streaming: true,
            cancellation: true,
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
        let answer = async {
            if request.stream {
                let response = self.post_chat(request).await?;
                Ok(event_stream(response.bytes_stream()))
            } else {
                self.generate_whole(request).await
            }
        };
        tokio::select! {
            _ = cancel.cancelled() => Err(BackendError::Unavailable),
            answer = answer => answer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_split_across_pieces_is_read_once() {
        let mut parser = SseParser::default();
        let line =
            "data: {\"choices\":[{\"delta\":{\"content\":\"hé\"},\"finish_reason\":null}]}\n\n";
        let bytes = line.as_bytes();
        // Cut in the middle of the two-byte letter.
        let cut = line.find('é').unwrap() + 1;
        assert!(parser.push(&bytes[..cut]).unwrap().is_empty());
        assert_eq!(
            parser.push(&bytes[cut..]).unwrap(),
            vec![BackendEvent::Delta("hé".into())]
        );
        assert!(parser.push(b"data: [DONE]\n\n").unwrap().is_empty());
    }

    #[test]
    fn bad_data_is_an_error() {
        let mut parser = SseParser::default();
        assert!(parser.push(b"data: {\"error\":\"boom\"}\n").is_err());
    }
}
