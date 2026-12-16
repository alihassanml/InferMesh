//! The worker list and the one waiting line.
//!
//! A request gets a `Permit` (one slot on one worker) at once, or waits in a
//! first-in, first-out line of limited size. Dropping the permit frees the slot.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use futures_util::future::join_all;
use tokio::{
    sync::{oneshot, OnceCell},
    time::Instant,
};

use crate::{
    backend::{HealthStatus, InferenceBackend},
    policy::{Candidate, Policy, PolicyKind},
};

const CHECK_TIMEOUT: Duration = Duration::from_secs(2);
/// Weight of the newest value in the two moving averages.
const OUTPUT_ALPHA: f64 = 0.1;
const SPEED_ALPHA: f64 = 0.2;
/// Very short answers give unreliable speed measurements.
const MIN_TOKENS_FOR_SPEED: u64 = 5;

/// How the answer length of a new request is guessed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputEstimate {
    /// The average of recent answers, never above `max_tokens`.
    Average,
    /// The request's `max_tokens`.
    MaxTokens,
}

impl std::str::FromStr for OutputEstimate {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "average" => Ok(Self::Average),
            "max-tokens" => Ok(Self::MaxTokens),
            _ => Err(()),
        }
    }
}

/// Settings for the token cost of a request.
#[derive(Debug, Clone, Copy)]
pub struct CostSettings {
    /// How expensive a prompt token is compared with an answer token.
    pub input_weight: f64,
    pub estimate: OutputEstimate,
    /// Answer length assumed before any answer has finished.
    pub default_output: f64,
    /// Tokens per second assumed before a worker was measured.
    pub start_speed: f64,
}

impl Default for CostSettings {
    fn default() -> Self {
        Self {
            input_weight: 0.2,
            estimate: OutputEstimate::Average,
            default_output: 128.0,
            start_speed: 20.0,
        }
    }
}

/// After this many failures in a row, a worker rests for `cooldown`. Then one
/// request is tried, and only a success brings it fully back.
#[derive(Debug, Clone, Copy)]
pub struct Breaker {
    pub failures: u32,
    pub cooldown: Duration,
}

impl Default for Breaker {
    fn default() -> Self {
        Self {
            failures: 3,
            cooldown: Duration::from_secs(30),
        }
    }
}

/// The state of one worker, for metrics.
#[derive(Debug, Clone, Copy)]
pub struct WorkerSnapshot {
    pub usable: bool,
    pub active: usize,
    pub outstanding: f64,
}

/// The size of one request. Zero `max_output_tokens` means unknown.
#[derive(Debug, Clone, Copy, Default)]
pub struct JobSize {
    pub input_tokens: u64,
    pub max_output_tokens: u32,
}

/// The work a request still adds to its worker.
#[derive(Debug, Clone, Copy, Default)]
struct Cost {
    input: f64,
    output: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmitError {
    ModelNotFound,
    NoEligibleWorker,
    QueueFull,
    QueueTimeout,
}

#[derive(Default)]
struct WorkerState {
    healthy: bool,
    /// The last list the worker gave. Kept while it is unhealthy.
    models: Vec<String>,
    active: usize,
    outstanding: f64,
    /// Zero until measured.
    speed: f64,
    /// Failed requests in a row.
    failures: u32,
    /// The circuit breaker is open until then.
    open_until: Option<Instant>,
}

impl WorkerState {
    fn resting(&self) -> bool {
        self.open_until.is_some_and(|until| Instant::now() < until)
    }

    fn serves(&self, model: &str) -> bool {
        self.models.iter().any(|known| known == model)
    }
}

struct Waiter {
    id: u64,
    model: String,
    size: JobSize,
    grant: oneshot::Sender<Permit>,
}

struct State {
    workers: Vec<WorkerState>,
    queue: VecDeque<Waiter>,
    next_id: u64,
    policy: Box<dyn Policy>,
    /// Average answer length of each model.
    output: HashMap<String, f64>,
    breaker: Breaker,
}

/// Why no worker can serve `model` now, even with a free slot.
fn unservable(workers: &[WorkerState], model: &str) -> Option<AdmitError> {
    if workers
        .iter()
        .any(|w| w.healthy && !w.resting() && w.serves(model))
    {
        return None;
    }
    let might_serve_later = workers
        .iter()
        .any(|w| (!w.healthy && w.models.is_empty()) || w.serves(model));
    Some(if might_serve_later {
        AdmitError::NoEligibleWorker
    } else {
        AdmitError::ModelNotFound
    })
}

pub struct Scheduler {
    backends: Vec<Arc<dyn InferenceBackend>>,
    max_in_flight: usize,
    queue_size: usize,
    costs: CostSettings,
    state: Mutex<State>,
    checked: OnceCell<()>,
}

impl Scheduler {
    pub fn new(
        backends: Vec<Arc<dyn InferenceBackend>>,
        max_in_flight: usize,
        queue_size: usize,
    ) -> Arc<Self> {
        let policy = PolicyKind::LeastInFlight.build();
        Self::with_policy(backends, max_in_flight, queue_size, policy)
    }

    pub fn with_policy(
        backends: Vec<Arc<dyn InferenceBackend>>,
        max_in_flight: usize,
        queue_size: usize,
        policy: Box<dyn Policy>,
    ) -> Arc<Self> {
        let costs = CostSettings::default();
        Self::with_settings(backends, max_in_flight, queue_size, policy, costs)
    }

    pub fn with_settings(
        backends: Vec<Arc<dyn InferenceBackend>>,
        max_in_flight: usize,
        queue_size: usize,
        policy: Box<dyn Policy>,
        costs: CostSettings,
    ) -> Arc<Self> {
        let workers = backends.iter().map(|_| WorkerState::default()).collect();
        Arc::new(Self {
            backends,
            max_in_flight,
            queue_size,
            costs,
            state: Mutex::new(State {
                workers,
                queue: VecDeque::new(),
                next_id: 0,
                policy,
                output: HashMap::new(),
                breaker: Breaker::default(),
            }),
            checked: OnceCell::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_breaker(&self, breaker: Breaker) {
        self.lock().breaker = breaker;
    }

    /// Fails the waiting requests nobody can serve, then fills free slots.
    fn settle(self: &Arc<Self>, mut state: MutexGuard<'_, State>) {
        let State { workers, queue, .. } = &mut *state;
        queue.retain(|waiter| unservable(workers, &waiter.model).is_none());
        self.dispatch(state);
    }

    fn cost(&self, state: &State, model: &str, size: JobSize) -> Cost {
        let limit = match size.max_output_tokens {
            0 => f64::INFINITY,
            tokens => f64::from(tokens),
        };
        let expected = match self.costs.estimate {
            OutputEstimate::MaxTokens if limit.is_finite() => limit,
            _ => state
                .output
                .get(model)
                .copied()
                .unwrap_or(self.costs.default_output)
                .min(limit),
        };
        Cost {
            input: self.costs.input_weight * size.input_tokens as f64,
            output: expected,
        }
    }

    /// Asks the policy to choose among healthy workers with a free slot, and
    /// books the request on the chosen one.
    fn assign(
        &self,
        state: &mut State,
        model: &str,
        size: JobSize,
        avoid: Option<usize>,
    ) -> Option<(usize, Cost)> {
        let cost = self.cost(state, model, size);
        let limit = state.breaker.failures;
        let mut candidates: Vec<Candidate> = state
            .workers
            .iter()
            .enumerate()
            .filter(|(_, w)| w.healthy && w.serves(model) && w.active < self.max_in_flight)
            // A worker that rested gets one trial request at a time.
            .filter(|(_, w)| !w.resting() && (w.failures < limit || w.active == 0))
            .map(|(worker, w)| Candidate {
                worker,
                active: w.active,
                outstanding: w.outstanding,
                speed: if w.speed > 0.0 {
                    w.speed
                } else {
                    self.costs.start_speed
                },
            })
            .collect();
        // A retry goes elsewhere when another worker is free.
        if candidates.len() > 1 {
            candidates.retain(|c| Some(c.worker) != avoid);
        }
        if candidates.is_empty() {
            return None;
        }
        let total = cost.input + cost.output;
        let chosen = state.policy.choose(&candidates, total);
        tracing::debug!(
            policy = state.policy.name(),
            chosen,
            request_cost = total,
            ?candidates,
            "routed"
        );
        state.workers[chosen].active += 1;
        state.workers[chosen].outstanding += total;
        Some((chosen, cost))
    }

    fn permit(self: &Arc<Self>, worker: usize, model: String, cost: Cost) -> Permit {
        Permit {
            scheduler: self.clone(),
            worker,
            model,
            left: cost,
        }
    }

    /// Takes a slot or a place in the line. Never waits.
    pub fn enqueue(self: &Arc<Self>, model: &str) -> Result<Ticket, AdmitError> {
        self.enqueue_sized(model, JobSize::default())
    }

    pub fn enqueue_sized(
        self: &Arc<Self>,
        model: &str,
        size: JobSize,
    ) -> Result<Ticket, AdmitError> {
        self.enqueue_avoiding(model, size, None)
    }

    /// Like `enqueue_sized`, but prefers any worker other than `avoid`.
    pub fn enqueue_avoiding(
        self: &Arc<Self>,
        model: &str,
        size: JobSize,
        avoid: Option<usize>,
    ) -> Result<Ticket, AdmitError> {
        let (grant, receiver) = oneshot::channel();
        let mut state = self.lock();
        if let Some(error) = unservable(&state.workers, model) {
            return Err(error);
        }
        if let Some((worker, cost)) = self.assign(&mut state, model, size, avoid) {
            drop(state);
            // Cannot fail: we hold the receiver.
            let _ = grant.send(self.permit(worker, model.to_string(), cost));
            return Ok(Ticket {
                receiver,
                _place: None,
            });
        }
        if state.queue.len() >= self.queue_size {
            return Err(AdmitError::QueueFull);
        }
        let id = state.next_id;
        state.next_id += 1;
        state.queue.push_back(Waiter {
            id,
            model: model.to_string(),
            size,
            grant,
        });
        Ok(Ticket {
            receiver,
            _place: Some(Place {
                scheduler: self.clone(),
                id,
            }),
        })
    }

    /// Gives free slots to waiting requests, oldest first.
    fn dispatch(self: &Arc<Self>, mut state: MutexGuard<'_, State>) {
        let mut grants = Vec::new();
        let mut index = 0;
        while index < state.queue.len() {
            let model = state.queue[index].model.clone();
            let size = state.queue[index].size;
            match self.assign(&mut state, &model, size, None) {
                Some((worker, cost)) => {
                    if let Some(waiter) = state.queue.remove(index) {
                        grants.push((waiter.grant, self.permit(worker, model, cost)));
                    }
                }
                None => index += 1,
            }
        }
        // Send without the lock: a permit that is not received is dropped here,
        // and dropping it takes the lock.
        drop(state);
        for (grant, permit) in grants {
            let _ = grant.send(permit);
        }
    }

    fn set_health(self: &Arc<Self>, worker: usize, healthy: bool, models: Vec<String>) {
        let mut state = self.lock();
        let State { workers, .. } = &mut *state;
        if workers[worker].healthy != healthy {
            if healthy {
                tracing::info!(worker, "worker is usable");
            } else {
                tracing::warn!(worker, "worker is not usable");
            }
        }
        workers[worker].healthy = healthy;
        if !models.is_empty() {
            workers[worker].models = models;
        }
        // Waiting requests that nobody can serve now fail at once.
        self.settle(state);
    }

    /// Stops using a worker until its next good health check.
    pub fn mark_unhealthy(self: &Arc<Self>, worker: usize) {
        self.set_health(worker, false, Vec::new());
    }

    async fn check(self: &Arc<Self>, worker: usize) {
        let backend = &self.backends[worker];
        let result = tokio::time::timeout(CHECK_TIMEOUT, async {
            let healthy = backend.health().await == HealthStatus::Healthy;
            let models = backend.models().await.unwrap_or_default();
            (healthy, models)
        })
        .await;
        let (healthy, models) = result.unwrap_or((false, Vec::new()));
        let models: Vec<String> = models.into_iter().map(|model| model.id).collect();
        self.set_health(worker, healthy && !models.is_empty(), models);
    }

    pub async fn refresh(self: &Arc<Self>) {
        join_all((0..self.backends.len()).map(|worker| self.check(worker))).await;
    }

    /// Makes sure every worker was checked once before it is used.
    pub async fn ensure_checked(self: &Arc<Self>) {
        self.checked.get_or_init(|| self.refresh()).await;
    }

    /// Checks every worker again and again, each on its own.
    pub fn start_health_checks(self: &Arc<Self>, interval: Duration) {
        for worker in 0..self.backends.len() {
            let scheduler = self.clone();
            tokio::spawn(async move {
                loop {
                    scheduler.check(worker).await;
                    tokio::time::sleep(interval + jitter(interval)).await;
                }
            });
        }
    }

    pub fn has_healthy_worker(&self) -> bool {
        self.lock().workers.iter().any(|w| w.healthy)
    }

    /// Models that a healthy worker serves, without repeats.
    pub fn models(&self) -> Vec<String> {
        let state = self.lock();
        let mut models: Vec<String> = state
            .workers
            .iter()
            .filter(|w| w.healthy)
            .flat_map(|w| w.models.iter().cloned())
            .collect();
        models.sort();
        models.dedup();
        models
    }

    pub fn snapshot(&self) -> Vec<WorkerSnapshot> {
        self.lock()
            .workers
            .iter()
            .map(|w| WorkerSnapshot {
                usable: w.healthy && !w.resting(),
                active: w.active,
                outstanding: w.outstanding,
            })
            .collect()
    }

    pub fn queue_depth(&self) -> usize {
        self.lock().queue.len()
    }

    pub fn active(&self, worker: usize) -> usize {
        self.lock().workers[worker].active
    }

    pub fn outstanding(&self, worker: usize) -> f64 {
        self.lock().workers[worker].outstanding
    }
}

/// Up to a fifth of the interval, so that checks do not all happen together.
pub(crate) fn jitter(interval: Duration) -> Duration {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos());
    interval.mul_f64(f64::from(nanos % 1000) / 5000.0)
}

/// A slot or a place in the line. Dropping it gives either one back.
pub struct Ticket {
    receiver: oneshot::Receiver<Permit>,
    _place: Option<Place>,
}

impl std::fmt::Debug for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ticket")
    }
}

impl Ticket {
    pub async fn wait(mut self, limit: Duration) -> Result<Permit, AdmitError> {
        match tokio::time::timeout(limit, &mut self.receiver).await {
            Ok(Ok(permit)) => Ok(permit),
            Ok(Err(_)) => Err(AdmitError::NoEligibleWorker),
            Err(_) => Err(AdmitError::QueueTimeout),
        }
    }
}

struct Place {
    scheduler: Arc<Scheduler>,
    id: u64,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut state = self.scheduler.lock();
        state.queue.retain(|waiter| waiter.id != self.id);
    }
}

/// One slot on one worker.
pub struct Permit {
    scheduler: Arc<Scheduler>,
    worker: usize,
    model: String,
    left: Cost,
}

impl Permit {
    pub fn worker(&self) -> usize {
        self.worker
    }

    pub fn backend(&self) -> Arc<dyn InferenceBackend> {
        self.scheduler.backends[self.worker].clone()
    }

    /// The prompt has been read.
    pub fn first_token(&mut self) {
        let done = std::mem::take(&mut self.left.input);
        self.reduce(done);
    }

    /// One answer token has arrived.
    pub fn token(&mut self) {
        let done = self.left.output.min(1.0);
        self.left.output -= done;
        self.reduce(done);
    }

    fn reduce(&self, tokens: f64) {
        if tokens > 0.0 {
            let mut state = self.scheduler.lock();
            let outstanding = &mut state.workers[self.worker].outstanding;
            *outstanding = (*outstanding - tokens).max(0.0);
        }
    }

    /// The worker failed this request.
    pub fn failed(&self) {
        let mut state = self.scheduler.lock();
        let breaker = state.breaker;
        let worker = &mut state.workers[self.worker];
        worker.failures = worker.failures.saturating_add(1);
        if worker.failures >= breaker.failures {
            worker.open_until = Some(Instant::now() + breaker.cooldown);
            tracing::warn!(worker = self.worker, "worker rests after repeated failures");
        }
        self.scheduler.settle(state);
    }

    /// Learns from a finished answer. `generation` is the time from the first
    /// token to the last, when it is known.
    pub fn succeeded(&self, tokens: u64, generation: Option<Duration>) {
        let mut state = self.scheduler.lock();
        state.workers[self.worker].failures = 0;
        state.workers[self.worker].open_until = None;
        if tokens == 0 {
            return;
        }
        let start = self.scheduler.costs.default_output;
        let average = state.output.entry(self.model.clone()).or_insert(start);
        *average += OUTPUT_ALPHA * (tokens as f64 - *average);

        let seconds = generation.map_or(0.0, |time| time.as_secs_f64());
        if tokens >= MIN_TOKENS_FOR_SPEED && seconds > 0.0 {
            let worker = &mut state.workers[self.worker];
            // Requests share the worker, so its total speed is about the speed
            // of this one times the number running.
            let measured = (tokens - 1) as f64 / seconds * worker.active as f64;
            worker.speed = if worker.speed > 0.0 {
                worker.speed + SPEED_ALPHA * (measured - worker.speed)
            } else {
                measured
            };
        }
    }
}

impl std::fmt::Debug for Permit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Permit(worker {})", self.worker)
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self.scheduler.lock();
        let worker = &mut state.workers[self.worker];
        worker.active = worker.active.saturating_sub(1);
        // Avoid a small remainder from rounding on an idle worker.
        worker.outstanding = if worker.active == 0 {
            0.0
        } else {
            (worker.outstanding - self.left.input - self.left.output).max(0.0)
        };
        self.scheduler.dispatch(state);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::backend::echo::EchoBackend;

    const LONG: Duration = Duration::from_secs(5);
    const SHORT: Duration = Duration::from_millis(20);

    async fn scheduler(healthy: &[bool], slots: usize, queue: usize) -> Arc<Scheduler> {
        let backends = healthy
            .iter()
            .map(|&healthy| {
                Arc::new(EchoBackend {
                    healthy,
                    ..EchoBackend::default()
                }) as Arc<dyn InferenceBackend>
            })
            .collect();
        let scheduler = Scheduler::new(backends, slots, queue);
        scheduler.ensure_checked().await;
        scheduler
    }

    #[tokio::test]
    async fn the_line_is_limited_and_in_order() {
        let s = scheduler(&[true], 1, 2).await;
        let first = s.enqueue("echo").unwrap().wait(LONG).await.unwrap();
        let second = s.enqueue("echo").unwrap();
        let third = s.enqueue("echo").unwrap();
        assert_eq!(s.enqueue("echo").unwrap_err(), AdmitError::QueueFull);
        assert_eq!((s.active(0), s.queue_depth()), (1, 2));

        drop(first);
        let second = second.wait(SHORT).await.unwrap();
        assert_eq!((s.active(0), s.queue_depth()), (1, 1));
        drop(second);
        drop(third.wait(SHORT).await.unwrap());
        assert_eq!((s.active(0), s.queue_depth()), (0, 0));
    }

    #[tokio::test]
    async fn a_request_that_leaves_frees_its_place() {
        let s = scheduler(&[true], 1, 1).await;
        let held = s.enqueue("echo").unwrap().wait(LONG).await.unwrap();
        drop(s.enqueue("echo").unwrap());
        assert_eq!(s.queue_depth(), 0);

        let waiting = s.enqueue("echo").unwrap();
        assert_eq!(
            waiting.wait(SHORT).await.unwrap_err(),
            AdmitError::QueueTimeout
        );
        assert_eq!(s.queue_depth(), 0);
        drop(held);
        assert_eq!(s.active(0), 0);
    }

    #[tokio::test]
    async fn an_unhealthy_worker_is_skipped() {
        let s = scheduler(&[false, true], 1, 0).await;
        let permit = s.enqueue("echo").unwrap().wait(LONG).await.unwrap();
        assert_eq!(permit.worker(), 1);
        assert_eq!(s.enqueue("missing").unwrap_err(), AdmitError::ModelNotFound);
    }

    #[tokio::test]
    async fn waiting_requests_fail_when_the_last_worker_goes_down() {
        let s = scheduler(&[true], 1, 1).await;
        let _held = s.enqueue("echo").unwrap().wait(LONG).await.unwrap();
        let waiting = s.enqueue("echo").unwrap();
        s.mark_unhealthy(0);
        assert_eq!(
            waiting.wait(LONG).await.unwrap_err(),
            AdmitError::NoEligibleWorker
        );
    }

    #[tokio::test]
    async fn the_slot_limit_holds_under_many_requests() {
        let s = scheduler(&[true, true], 3, 100).await;
        let busy = Arc::new(AtomicUsize::new(0));
        let tasks: Vec<_> = (0..100)
            .map(|number| {
                let (s, busy) = (s.clone(), busy.clone());
                tokio::spawn(async move {
                    let ticket = s.enqueue("echo").unwrap();
                    // Some leave without waiting.
                    if number % 7 == 0 {
                        return;
                    }
                    let permit = ticket.wait(LONG).await.unwrap();
                    assert!(busy.fetch_add(1, Ordering::SeqCst) < 6);
                    tokio::task::yield_now().await;
                    busy.fetch_sub(1, Ordering::SeqCst);
                    drop(permit);
                })
            })
            .collect();
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!((s.active(0), s.active(1), s.queue_depth()), (0, 0, 0));
    }

    #[tokio::test]
    async fn outstanding_tokens_go_down_and_return_to_zero() {
        let s = scheduler(&[true], 2, 0).await;
        let size = JobSize {
            input_tokens: 100,
            max_output_tokens: 50,
        };
        let mut permit = s
            .enqueue_sized("echo", size)
            .unwrap()
            .wait(LONG)
            .await
            .unwrap();
        // 100 prompt tokens at weight 0.2, and at most 50 answer tokens.
        assert_eq!(s.outstanding(0), 70.0);
        permit.first_token();
        assert_eq!(s.outstanding(0), 50.0);
        permit.token();
        assert_eq!(s.outstanding(0), 49.0);
        drop(permit);
        assert_eq!(s.outstanding(0), 0.0);
    }
}
