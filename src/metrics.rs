//! Counters and histograms in the Prometheus text format. Labels come from
//! fixed lists only, never from request data.

use std::{
    fmt::Write as _,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use serde_json::{json, Map, Value};

use crate::{scheduler::WorkerSnapshot, state::RequestState};

/// Upper bounds of the histogram buckets, in seconds.
const BOUNDS: [f64; 12] = [
    0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 300.0,
];

const OUTCOMES: [(RequestState, &str); 6] = [
    (RequestState::Succeeded, "succeeded"),
    (RequestState::Rejected, "rejected"),
    (RequestState::Failed, "failed"),
    (RequestState::TimedOut, "timed_out"),
    (RequestState::Cancelled, "cancelled"),
    (RequestState::ShuttingDown, "shutting_down"),
];

#[derive(Debug, Default)]
pub struct Histogram {
    buckets: [AtomicU64; 12],
    count: AtomicU64,
    sum_micros: AtomicU64,
}

impl Histogram {
    pub fn observe(&self, value: Duration) {
        let seconds = value.as_secs_f64();
        for (bucket, bound) in self.buckets.iter().zip(BOUNDS) {
            if seconds <= bound {
                bucket.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.count.fetch_add(1, Ordering::Relaxed);
        let micros = u64::try_from(value.as_micros()).unwrap_or(u64::MAX);
        self.sum_micros.fetch_add(micros, Ordering::Relaxed);
    }

    fn summary(&self) -> Value {
        let count = self.count.load(Ordering::Relaxed);
        let sum = self.sum_micros.load(Ordering::Relaxed) as f64 / 1_000_000.0;
        let average = (count > 0).then(|| sum / count as f64);
        json!({ "count": count, "average_seconds": average })
    }

    fn render(&self, out: &mut String, name: &str) {
        let count = self.count.load(Ordering::Relaxed);
        let _ = writeln!(out, "# TYPE {name} histogram");
        for (bucket, bound) in self.buckets.iter().zip(BOUNDS) {
            let value = bucket.load(Ordering::Relaxed);
            let _ = writeln!(out, "{name}_bucket{{le=\"{bound}\"}} {value}");
        }
        let _ = writeln!(out, "{name}_bucket{{le=\"+Inf\"}} {count}");
        let sum = self.sum_micros.load(Ordering::Relaxed) as f64 / 1_000_000.0;
        let _ = writeln!(out, "{name}_sum {sum}");
        let _ = writeln!(out, "{name}_count {count}");
    }
}

#[derive(Debug, Default)]
pub struct Metrics {
    outcomes: [AtomicU64; 6],
    retries: AtomicU64,
    duration: Histogram,
    pub queue_wait: Histogram,
    pub first_token: Histogram,
}

impl Metrics {
    pub fn finished(&self, state: RequestState, took: Duration) {
        for (counter, (outcome, _)) in self.outcomes.iter().zip(OUTCOMES) {
            if outcome == state {
                counter.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.duration.observe(took);
    }

    pub fn retried(&self) {
        self.retries.fetch_add(1, Ordering::Relaxed);
    }

    /// The same totals for the web page.
    pub fn summary(&self) -> Value {
        let requests: Map<String, Value> = self
            .outcomes
            .iter()
            .zip(OUTCOMES)
            .map(|(counter, (_, name))| (name.to_string(), json!(counter.load(Ordering::Relaxed))))
            .collect();
        json!({
            "requests": requests,
            "retries": self.retries.load(Ordering::Relaxed),
            "duration": self.duration.summary(),
            "queue_wait": self.queue_wait.summary(),
            "first_token": self.first_token.summary(),
        })
    }

    pub fn render(&self, queue_depth: usize, workers: &[WorkerSnapshot]) -> String {
        let mut out = String::from("# TYPE infermesh_requests_total counter\n");
        for (counter, (_, name)) in self.outcomes.iter().zip(OUTCOMES) {
            let value = counter.load(Ordering::Relaxed);
            let _ = writeln!(
                out,
                "infermesh_requests_total{{outcome=\"{name}\"}} {value}"
            );
        }
        let retries = self.retries.load(Ordering::Relaxed);
        let _ = writeln!(out, "# TYPE infermesh_retries_total counter");
        let _ = writeln!(out, "infermesh_retries_total {retries}");
        let _ = writeln!(out, "# TYPE infermesh_queue_depth gauge");
        let _ = writeln!(out, "infermesh_queue_depth {queue_depth}");
        let _ = writeln!(out, "# TYPE infermesh_worker_usable gauge");
        let _ = writeln!(out, "# TYPE infermesh_worker_active_requests gauge");
        let _ = writeln!(out, "# TYPE infermesh_worker_outstanding_tokens gauge");
        for (worker, w) in workers.iter().enumerate() {
            let usable = u8::from(w.usable);
            let _ = writeln!(
                out,
                "infermesh_worker_usable{{worker=\"{worker}\"}} {usable}"
            );
            let _ = writeln!(
                out,
                "infermesh_worker_active_requests{{worker=\"{worker}\"}} {}",
                w.active
            );
            let _ = writeln!(
                out,
                "infermesh_worker_outstanding_tokens{{worker=\"{worker}\"}} {}",
                w.outstanding
            );
        }
        self.duration
            .render(&mut out, "infermesh_request_duration_seconds");
        self.queue_wait
            .render(&mut out, "infermesh_queue_wait_seconds");
        self.first_token
            .render(&mut out, "infermesh_time_to_first_token_seconds");
        out
    }
}
