//! The worker list and the one waiting line.
//!
//! A request gets a `Permit` (one slot on one worker) at once, or waits in a
//! first-in, first-out line of limited size. Dropping the permit frees the slot.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use futures_util::future::join_all;
use tokio::sync::{oneshot, OnceCell};

use crate::backend::{HealthStatus, InferenceBackend};

const CHECK_TIMEOUT: Duration = Duration::from_secs(2);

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
}

impl WorkerState {
    fn serves(&self, model: &str) -> bool {
        self.models.iter().any(|known| known == model)
    }
}

struct Waiter {
    id: u64,
    model: String,
    grant: oneshot::Sender<Permit>,
}

struct State {
    workers: Vec<WorkerState>,
    queue: VecDeque<Waiter>,
    next_id: u64,
}

/// Why no worker can serve `model` now, even with a free slot.
fn unservable(workers: &[WorkerState], model: &str) -> Option<AdmitError> {
    if workers.iter().any(|w| w.healthy && w.serves(model)) {
        return None;
    }
    let might_serve_later = workers
        .iter()
        .any(|w| !w.healthy && (w.models.is_empty() || w.serves(model)));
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
    state: Mutex<State>,
    checked: OnceCell<()>,
}

impl Scheduler {
    pub fn new(
        backends: Vec<Arc<dyn InferenceBackend>>,
        max_in_flight: usize,
        queue_size: usize,
    ) -> Arc<Self> {
        let workers = backends.iter().map(|_| WorkerState::default()).collect();
        Arc::new(Self {
            backends,
            max_in_flight,
            queue_size,
            state: Mutex::new(State {
                workers,
                queue: VecDeque::new(),
                next_id: 0,
            }),
            checked: OnceCell::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn free_worker(&self, state: &State, model: &str) -> Option<usize> {
        // Phase 4 takes the first free worker. Policies come in phase 5.
        state
            .workers
            .iter()
            .position(|w| w.healthy && w.serves(model) && w.active < self.max_in_flight)
    }

    /// Takes a slot or a place in the line. Never waits.
    pub fn enqueue(self: &Arc<Self>, model: &str) -> Result<Ticket, AdmitError> {
        let (grant, receiver) = oneshot::channel();
        let mut state = self.lock();
        if let Some(error) = unservable(&state.workers, model) {
            return Err(error);
        }
        if let Some(worker) = self.free_worker(&state, model) {
            state.workers[worker].active += 1;
            drop(state);
            // Cannot fail: we hold the receiver.
            let _ = grant.send(Permit {
                scheduler: self.clone(),
                worker,
            });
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
            match self.free_worker(&state, &state.queue[index].model) {
                Some(worker) => {
                    state.workers[worker].active += 1;
                    if let Some(waiter) = state.queue.remove(index) {
                        grants.push((waiter.grant, worker));
                    }
                }
                None => index += 1,
            }
        }
        // Send without the lock: a permit that is not received is dropped here,
        // and dropping it takes the lock.
        drop(state);
        for (grant, worker) in grants {
            let _ = grant.send(Permit {
                scheduler: self.clone(),
                worker,
            });
        }
    }

    fn set_health(self: &Arc<Self>, worker: usize, healthy: bool, models: Vec<String>) {
        let mut state = self.lock();
        let State { workers, queue, .. } = &mut *state;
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
        queue.retain(|waiter| unservable(workers, &waiter.model).is_none());
        self.dispatch(state);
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

    pub fn queue_depth(&self) -> usize {
        self.lock().queue.len()
    }

    pub fn active(&self, worker: usize) -> usize {
        self.lock().workers[worker].active
    }
}

/// Up to a fifth of the interval, so that checks do not all happen together.
fn jitter(interval: Duration) -> Duration {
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
}

impl Permit {
    pub fn worker(&self) -> usize {
        self.worker
    }

    pub fn backend(&self) -> Arc<dyn InferenceBackend> {
        self.scheduler.backends[self.worker].clone()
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
        let active = &mut state.workers[self.worker].active;
        *active = active.saturating_sub(1);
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
}
