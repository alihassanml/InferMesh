//! Routing policies. A policy only chooses among workers that have a free slot.

use std::str::FromStr;

/// One worker that could take the request now.
#[derive(Debug, Clone, Copy)]
pub struct Candidate {
    pub worker: usize,
    /// Requests it is running.
    pub active: usize,
    /// Tokens of work it has not finished.
    pub outstanding: f64,
    /// Tokens per second, learned from finished requests.
    pub speed: f64,
}

pub trait Policy: Send {
    /// Name and version, recorded with every experiment.
    fn name(&self) -> &'static str;

    /// Returns the `worker` number of one candidate. `candidates` is never empty.
    fn choose(&mut self, candidates: &[Candidate], request_cost: f64) -> usize;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyKind {
    RoundRobin,
    LeastInFlight,
    WorkloadAware,
}

impl PolicyKind {
    pub fn build(self) -> Box<dyn Policy> {
        match self {
            Self::RoundRobin => Box::new(RoundRobin::default()),
            Self::LeastInFlight => Box::new(LeastInFlight::default()),
            Self::WorkloadAware => Box::new(WorkloadAware::default()),
        }
    }
}

impl FromStr for PolicyKind {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "round-robin" => Ok(Self::RoundRobin),
            "least-in-flight" => Ok(Self::LeastInFlight),
            "workload-aware" => Ok(Self::WorkloadAware),
            _ => Err(()),
        }
    }
}

/// Fixed order for equal workers: the ones after the last choice come first.
/// Without this, the first worker in the list would get every tie.
#[derive(Default)]
struct Turn(Option<usize>);

impl Turn {
    fn key(&self, worker: usize) -> (bool, usize) {
        (self.0.is_some_and(|last| worker <= last), worker)
    }
}

#[derive(Default)]
pub struct RoundRobin(Turn);

impl Policy for RoundRobin {
    fn name(&self) -> &'static str {
        "round-robin/1"
    }

    fn choose(&mut self, candidates: &[Candidate], _request_cost: f64) -> usize {
        let chosen = candidates
            .iter()
            .min_by_key(|c| self.0.key(c.worker))
            .map_or(0, |c| c.worker);
        self.0 = Turn(Some(chosen));
        chosen
    }
}

#[derive(Default)]
pub struct LeastInFlight(Turn);

impl Policy for LeastInFlight {
    fn name(&self) -> &'static str {
        "least-in-flight/1"
    }

    fn choose(&mut self, candidates: &[Candidate], _request_cost: f64) -> usize {
        let chosen = candidates
            .iter()
            .min_by_key(|c| (c.active, self.0.key(c.worker)))
            .map_or(0, |c| c.worker);
        self.0 = Turn(Some(chosen));
        chosen
    }
}

/// Lowest expected finish time: `(outstanding + cost) / speed`. With equal
/// speeds this is the worker with the least outstanding tokens.
#[derive(Default)]
pub struct WorkloadAware(Turn);

impl Policy for WorkloadAware {
    fn name(&self) -> &'static str {
        "workload-aware/1"
    }

    fn choose(&mut self, candidates: &[Candidate], request_cost: f64) -> usize {
        let score = |c: &Candidate| (c.outstanding + request_cost) / c.speed;
        let chosen = candidates
            .iter()
            .min_by(|a, b| {
                score(a)
                    .total_cmp(&score(b))
                    .then_with(|| self.0.key(a.worker).cmp(&self.0.key(b.worker)))
            })
            .map_or(0, |c| c.worker);
        self.0 = Turn(Some(chosen));
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidates(active: &[(usize, usize)]) -> Vec<Candidate> {
        active
            .iter()
            .map(|&(worker, active)| Candidate {
                worker,
                active,
                outstanding: 0.0,
                speed: 1.0,
            })
            .collect()
    }

    #[test]
    fn round_robin_takes_turns_and_skips_busy_workers() {
        let mut policy = RoundRobin::default();
        let all = candidates(&[(0, 9), (1, 0), (2, 0)]);
        let picks: Vec<usize> = (0..4).map(|_| policy.choose(&all, 1.0)).collect();
        assert_eq!(picks, [0, 1, 2, 0]);
        // Worker 1 is full, so it is not a candidate.
        assert_eq!(policy.choose(&candidates(&[(0, 0), (2, 0)]), 1.0), 2);
    }

    #[test]
    fn least_in_flight_takes_the_quietest_worker() {
        let mut policy = LeastInFlight::default();
        assert_eq!(
            policy.choose(&candidates(&[(0, 2), (1, 1), (2, 3)]), 1.0),
            1
        );
        let equal = candidates(&[(0, 0), (1, 0), (2, 0)]);
        assert_eq!(policy.choose(&equal, 1.0), 2);
        assert_eq!(policy.choose(&equal, 1.0), 0);
    }

    #[test]
    fn workload_aware_counts_work_and_speed() {
        let worker = |worker, outstanding, speed| Candidate {
            worker,
            active: 1,
            outstanding,
            speed,
        };
        let mut policy = WorkloadAware::default();
        let equal_speed = [worker(0, 500.0, 1.0), worker(1, 50.0, 1.0)];
        assert_eq!(policy.choose(&equal_speed, 10.0), 1);

        // With different speeds, the size of the new request changes the choice.
        let mixed = [worker(0, 0.0, 1.0), worker(1, 100.0, 4.0)];
        assert_eq!(policy.choose(&mixed, 10.0), 0);
        assert_eq!(policy.choose(&mixed, 100.0), 1);
    }
}
