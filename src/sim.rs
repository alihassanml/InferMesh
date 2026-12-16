//! A simulated model server, for comparing policies without real hardware.
//!
//! It has a limited number of slots, takes longer for longer prompts, and gets
//! slower when it runs several requests. Results from it are **simulated**.
//!
//! The load generator puts the true answer length at the start of the prompt as
//! `out=N `. Only the simulator reads it; the gateway and policies do not.

use std::{
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use async_trait::async_trait;
use futures_util::stream;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::{
    api::Role,
    backend::{
        BackendCapabilities, BackendError, BackendEvent, BackendRequest, BackendStream,
        FinishReason, HealthStatus, InferenceBackend, ModelDescriptor,
    },
};

pub const SIM_MODEL: &str = "sim";

#[derive(Debug, Clone, Copy)]
pub struct SimProfile {
    /// Prompt tokens read per second by one request alone.
    pub prompt_per_sec: f64,
    /// Answer tokens written per second by one request alone.
    pub output_per_sec: f64,
    /// 1.0 is normal; 0.5 is a worker at half speed.
    pub speed: f64,
    pub slots: usize,
    /// Each extra running request makes every step this much slower.
    pub slowdown_per_extra: f64,
    /// Random change of each step, as a share: 0.1 is plus or minus 10%.
    pub jitter: f64,
}

/// A small repeatable random number generator (SplitMix64).
#[derive(Debug, Clone)]
pub struct Rng(pub u64);

impl Rng {
    /// A number from 0 up to, but not including, 1.
    pub fn next_f64(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// 1.0 plus or minus `share`.
    pub fn around_one(&mut self, share: f64) -> f64 {
        1.0 + share * (2.0 * self.next_f64() - 1.0)
    }
}

pub struct SimBackend {
    profile: SimProfile,
    seed: u64,
    started: AtomicU64,
    slots: Arc<Semaphore>,
    active: Arc<AtomicUsize>,
}

impl SimBackend {
    pub fn new(profile: SimProfile, seed: u64) -> Self {
        Self {
            profile,
            seed,
            started: AtomicU64::new(0),
            slots: Arc::new(Semaphore::new(profile.slots)),
            active: Arc::default(),
        }
    }
}

/// A held slot. Dropping it, for example on cancel, frees the worker.
struct Running {
    active: Arc<AtomicUsize>,
    _slot: OwnedSemaphorePermit,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Answer {
    profile: SimProfile,
    rng: Rng,
    slots: Arc<Semaphore>,
    active: Arc<AtomicUsize>,
    running: Option<Running>,
    prompt_tokens: u64,
    left: u64,
    reason: FinishReason,
    done: bool,
}

impl Answer {
    /// Seconds for one step, given how busy the worker is now.
    fn step(&mut self, tokens: f64, per_sec: f64) -> Duration {
        let others = self.active.load(Ordering::SeqCst).saturating_sub(1) as f64;
        let slowdown = 1.0 + self.profile.slowdown_per_extra * others;
        let jitter = self.rng.around_one(self.profile.jitter);
        Duration::from_secs_f64(tokens / (per_sec * self.profile.speed) * slowdown * jitter)
    }
}

#[async_trait]
impl InferenceBackend for SimBackend {
    async fn health(&self) -> HealthStatus {
        HealthStatus::Healthy
    }

    async fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            streaming: true,
            cancellation: true,
        }
    }

    async fn models(&self) -> Result<Vec<ModelDescriptor>, BackendError> {
        Ok(vec![ModelDescriptor {
            id: SIM_MODEL.to_string(),
        }])
    }

    async fn generate(
        &self,
        request: BackendRequest,
        _cancel: CancellationToken,
    ) -> Result<BackendStream, BackendError> {
        let prompt = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map(|m| m.content.as_str())
            .unwrap_or_default();
        let wanted: u64 = prompt
            .strip_prefix("out=")
            .and_then(|rest| rest.split(' ').next())
            .and_then(|number| number.parse().ok())
            .unwrap_or(16);
        let limit = u64::from(request.max_output_tokens);
        let number = self.started.fetch_add(1, Ordering::SeqCst);
        let answer = Answer {
            profile: self.profile,
            rng: Rng(self.seed.wrapping_mul(1_000_003).wrapping_add(number)),
            slots: self.slots.clone(),
            active: self.active.clone(),
            running: None,
            prompt_tokens: (prompt.chars().count() as u64).div_ceil(4),
            left: wanted.clamp(1, limit),
            reason: if wanted > limit {
                FinishReason::Length
            } else {
                FinishReason::Stop
            },
            done: false,
        };

        Ok(Box::pin(stream::unfold(answer, |mut answer| async move {
            if answer.done {
                return None;
            }
            if answer.running.is_none() {
                let slot = answer.slots.clone().acquire_owned().await.ok()?;
                answer.active.fetch_add(1, Ordering::SeqCst);
                answer.running = Some(Running {
                    active: answer.active.clone(),
                    _slot: slot,
                });
                let read = answer.step(answer.prompt_tokens as f64, answer.profile.prompt_per_sec);
                tokio::time::sleep(read).await;
            }
            if answer.left == 0 {
                answer.done = true;
                answer.running = None;
                let reason = answer.reason;
                return Some((Ok(BackendEvent::Done(reason)), answer));
            }
            let write = answer.step(1.0, answer.profile.output_per_sec);
            tokio::time::sleep(write).await;
            answer.left -= 1;
            Some((Ok(BackendEvent::Delta("x ".to_string())), answer))
        })))
    }
}
