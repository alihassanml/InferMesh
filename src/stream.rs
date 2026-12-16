//! Sends an answer to the client piece by piece, as server-sent events.
//!
//! A small bounded channel sits between the model server and the client. When
//! the client is slow the channel fills, and reading from the server pauses.

use std::{convert::Infallible, time::Duration};

use futures_util::{stream, Stream, StreamExt};
use serde_json::{json, Value};
use tokio::{
    sync::mpsc,
    time::{timeout_at, Instant},
};
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::{
    backend::{BackendEvent, BackendStream},
    envelope::RequestId,
    error::GatewayError,
    scheduler::Permit,
    state::{Lifecycle, RequestState},
};

/// Pieces that may wait for a slow client.
const CHANNEL_SIZE: usize = 16;

pub struct StreamJob {
    pub request_id: RequestId,
    pub model: String,
    pub created: u64,
    pub deadline: Instant,
    pub idle_timeout: Duration,
    /// Cancelled when the server can wait no longer for running requests.
    pub abort: CancellationToken,
    pub lifecycle: Lifecycle,
    /// Cancels backend work when the job ends.
    pub cancel_on_exit: DropGuard,
    /// The worker slot, held until the answer is complete.
    pub permit: Permit,
}

impl StreamJob {
    /// `first` is the event already received from the backend.
    pub fn spawn(
        self,
        first: BackendEvent,
        rest: BackendStream,
    ) -> impl Stream<Item = Result<String, Infallible>> {
        let (sender, receiver) = mpsc::channel(CHANNEL_SIZE);
        tokio::spawn(self.run(first, rest, sender));
        stream::unfold(receiver, |mut receiver| async move {
            receiver.recv().await.map(|text| (Ok(text), receiver))
        })
    }

    async fn run(self, first: BackendEvent, rest: BackendStream, sender: mpsc::Sender<String>) {
        let StreamJob {
            request_id,
            model,
            created,
            deadline,
            idle_timeout,
            abort,
            mut lifecycle,
            cancel_on_exit: _cancel_on_exit,
            mut permit,
        } = self;
        let chunk = |delta: Value, finish_reason: Value| {
            event(&json!({
                "id": format!("chatcmpl-{request_id}"),
                "object": "chat.completion.chunk",
                "created": created,
                "model": model,
                "choices": [{ "index": 0, "delta": delta, "finish_reason": finish_reason }],
            }))
        };

        let (outcome, worker_failed) = tokio::select! {
            biased;
            // The client is gone. Dropping `lifecycle` records a cancellation.
            _ = sender.closed() => return,
            _ = abort.cancelled() => (Err(GatewayError::ShuttingDown), false),
            result = timeout_at(deadline, forward(first, rest, &sender, idle_timeout, chunk, &mut permit)) => {
                match result {
                    Ok(inner) => {
                        let failed = inner.is_err();
                        (inner, failed)
                    }
                    // The whole deadline passed: a long request or a slow client.
                    Err(_) => (Err(GatewayError::Timeout), false),
                }
            }
        };

        if worker_failed {
            permit.failed();
        }

        match outcome {
            Ok(()) => {
                lifecycle.advance(RequestState::Succeeded);
            }
            // The status line is already sent, so the error goes in the stream.
            Err(error) => {
                lifecycle.fail(&error);
                let _ = sender.try_send(event(&error.body(&request_id)));
            }
        }
    }
}

fn event(value: &Value) -> String {
    format!("data: {value}\n\n")
}

async fn forward(
    first: BackendEvent,
    mut rest: BackendStream,
    sender: &mpsc::Sender<String>,
    idle_timeout: Duration,
    chunk: impl Fn(Value, Value) -> String,
    permit: &mut Permit,
) -> Result<(), GatewayError> {
    // The first event is here, so the prompt has been read.
    permit.first_token();
    let started = Instant::now();
    let mut tokens = 0;
    // A send fails only when the client has gone; `run` handles that case.
    let send = |text: String| async move { sender.send(text).await.is_ok() };

    if !send(chunk(
        json!({ "role": "assistant", "content": "" }),
        Value::Null,
    ))
    .await
    {
        return Ok(());
    }
    let mut next = first;
    loop {
        match next {
            BackendEvent::Delta(text) => {
                if !text.is_empty() {
                    // Servers send about one token in each piece.
                    tokens += 1;
                    permit.token();
                    if !send(chunk(json!({ "content": text }), Value::Null)).await {
                        return Ok(());
                    }
                }
            }
            BackendEvent::Done(reason) => {
                permit.succeeded(tokens, Some(started.elapsed()));
                send(chunk(json!({}), json!(reason.as_str()))).await;
                send("data: [DONE]\n\n".to_string()).await;
                return Ok(());
            }
        }
        next = tokio::time::timeout(idle_timeout, rest.next())
            .await
            .map_err(|_| GatewayError::Timeout)?
            // Ending without `Done` means the answer was cut off.
            .ok_or(GatewayError::Backend)?
            .map_err(|_| GatewayError::Backend)?;
    }
}
