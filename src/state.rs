//! Request states. Every request ends in exactly one final state.

use std::sync::Arc;

use tokio::time::Instant;

use crate::{envelope::RequestId, error::GatewayError, metrics::Metrics};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestState {
    Received,
    Validating,
    Admitted,
    Queued,
    Dispatched,
    Streaming,
    Succeeded,
    Rejected,
    Failed,
    TimedOut,
    Cancelled,
    ShuttingDown,
}

impl RequestState {
    pub fn is_final(self) -> bool {
        matches!(
            self,
            Self::Succeeded
                | Self::Rejected
                | Self::Failed
                | Self::TimedOut
                | Self::Cancelled
                | Self::ShuttingDown
        )
    }

    pub fn can_move_to(self, next: Self) -> bool {
        use RequestState::*;
        if self.is_final() {
            return false;
        }
        match next {
            Failed | TimedOut | Cancelled | ShuttingDown => true,
            Rejected => matches!(self, Validating | Admitted),
            Validating => self == Received,
            Admitted => self == Validating,
            // A retry goes from `Dispatched` back into the line.
            Queued => matches!(self, Admitted | Dispatched),
            Dispatched => self == Queued,
            Streaming => self == Dispatched,
            Succeeded => self == Streaming,
            Received => false,
        }
    }
}

/// Tracks one request. If it is dropped before a final state (for example the
/// client disconnects), it is recorded as cancelled.
#[derive(Debug)]
pub struct Lifecycle {
    id: RequestId,
    state: RequestState,
    started: Instant,
    metrics: Option<Arc<Metrics>>,
}

impl Lifecycle {
    pub fn new(id: RequestId) -> Self {
        Self {
            id,
            state: RequestState::Received,
            started: Instant::now(),
            metrics: None,
        }
    }

    /// Counts the final state of this request.
    pub fn with_metrics(mut self, metrics: Arc<Metrics>) -> Self {
        self.metrics = Some(metrics);
        self
    }

    pub fn state(&self) -> RequestState {
        self.state
    }

    /// Returns false, and changes nothing, if the move is not allowed.
    pub fn advance(&mut self, next: RequestState) -> bool {
        if !self.state.can_move_to(next) {
            tracing::error!(request_id = %self.id, from = ?self.state, to = ?next, "bad state change");
            return false;
        }
        self.state = next;
        if next.is_final() {
            tracing::info!(request_id = %self.id, state = ?next, "request finished");
            if let Some(metrics) = &self.metrics {
                metrics.finished(next, self.started.elapsed());
            }
        }
        true
    }

    pub fn fail(&mut self, error: &GatewayError) {
        let next = match error {
            GatewayError::Timeout | GatewayError::QueueTimeout => RequestState::TimedOut,
            GatewayError::ShuttingDown => RequestState::ShuttingDown,
            _ if self.state.can_move_to(RequestState::Rejected) => RequestState::Rejected,
            _ => RequestState::Failed,
        };
        self.advance(next);
    }
}

impl Drop for Lifecycle {
    fn drop(&mut self) {
        if !self.state.is_final() {
            self.advance(RequestState::Cancelled);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RequestState::*;
    use super::*;

    #[test]
    fn normal_path_is_allowed() {
        let mut lifecycle = Lifecycle::new(RequestId::generate());
        for next in [
            Validating, Admitted, Queued, Dispatched, Streaming, Succeeded,
        ] {
            assert!(lifecycle.advance(next), "{next:?}");
        }
        assert_eq!(lifecycle.state(), Succeeded);
    }

    #[test]
    fn a_final_state_never_changes() {
        for last in [
            Succeeded,
            Rejected,
            Failed,
            TimedOut,
            Cancelled,
            ShuttingDown,
        ] {
            for next in [Validating, Succeeded, Failed, Cancelled] {
                assert!(!last.can_move_to(next), "{last:?} -> {next:?}");
            }
        }
    }

    #[test]
    fn steps_cannot_be_skipped() {
        assert!(!Received.can_move_to(Dispatched));
        assert!(!Validating.can_move_to(Succeeded));
        assert!(!Streaming.can_move_to(Rejected));
    }
}
