//! Compares routing policies on simulated workers, in simulated time.
//!
//! The real gateway code runs; only the model servers are simulated. Run with
//! `cargo run --release --bin bench -- <output folder> <policy> [<policy>...]`.

use std::{error::Error, fmt::Write as _, fs, path::PathBuf, sync::Arc, time::Duration};

use axum::{body::Body, http::Request, Router};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use infermesh::{
    backend::InferenceBackend,
    config::Config,
    policy::PolicyKind,
    scheduler::{CostSettings, OutputEstimate, Scheduler},
    server::{router, AppState, QUEUE_WAIT_HEADER},
    sim::{Rng, SimBackend, SimProfile, SIM_MODEL},
};
use serde_json::{json, Value};
use tokio::time::Instant;
use tower::ServiceExt;

// The test plan. It was written before the first comparison: do not tune it
// after seeing results.

/// Speeds measured on an Apple M1 Pro, CPU only, with `qwen3.5:4b`.
const PROMPT_PER_SEC: f64 = 100.0;
const OUTPUT_PER_SEC: f64 = 27.0;
/// Assumed, not measured: how much running requests slow each other down.
const SLOWDOWN_PER_EXTRA: f64 = 0.5;
const SLOTS: usize = 4;

/// Name, share of requests, prompt tokens, answer tokens.
const CLASSES: [(&str, f64, f64, f64); 3] = [
    ("short", 0.6, 50.0, 20.0),
    ("medium", 0.3, 400.0, 100.0),
    ("long", 0.1, 2000.0, 400.0),
];
/// Sizes vary by plus or minus this share.
const SIZE_SPREAD: f64 = 0.3;

const SCENARIOS: [(&str, [f64; 3]); 2] = [
    ("equal workers", [1.0, 1.0, 1.0]),
    ("one half-speed worker", [1.0, 1.0, 0.5]),
];
/// Share of the estimated capacity of all workers together.
const LOADS: [f64; 2] = [0.5, 0.8];
const SEEDS: [u64; 5] = [1, 2, 3, 4, 5];
const REQUESTS: usize = 500;
/// First requests of a run, not counted.
const WARMUP: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Variant {
    name: &'static str,
    policy: PolicyKind,
    /// The request says the true answer length, to show the best possible case.
    known_lengths: bool,
}

fn variant(name: &str) -> Option<Variant> {
    let (name, policy, known_lengths) = match name {
        "round-robin" => ("round-robin", PolicyKind::RoundRobin, false),
        "least-in-flight" => ("least-in-flight", PolicyKind::LeastInFlight, false),
        "workload-aware" => ("workload-aware", PolicyKind::WorkloadAware, false),
        "workload-aware-known-lengths" => (
            "workload-aware-known-lengths",
            PolicyKind::WorkloadAware,
            true,
        ),
        _ => return None,
    };
    Some(Variant {
        name,
        policy,
        known_lengths,
    })
}

#[derive(Debug, Clone, Copy)]
struct Job {
    class: &'static str,
    arrival: Duration,
    prompt_tokens: u64,
    output_tokens: u64,
}

/// Requests arrive at a fixed average rate, however slow the answers are.
fn workload(seed: u64, rate: f64) -> Vec<Job> {
    let mut rng = Rng(seed);
    let mut at = 0.0;
    (0..REQUESTS)
        .map(|_| {
            at += -(1.0 - rng.next_f64()).ln() / rate;
            let pick = rng.next_f64();
            let mut sum = 0.0;
            let class = CLASSES
                .iter()
                .find(|class| {
                    sum += class.1;
                    pick < sum
                })
                .unwrap_or(&CLASSES[CLASSES.len() - 1]);
            Job {
                class: class.0,
                arrival: Duration::from_secs_f64(at),
                prompt_tokens: (class.2 * rng.around_one(SIZE_SPREAD)).round() as u64,
                output_tokens: (class.3 * rng.around_one(SIZE_SPREAD)).round() as u64,
            }
        })
        .collect()
}

/// Requests per second that the workers can roughly finish together.
fn capacity(speeds: &[f64]) -> f64 {
    let mean = |pick: fn(&(&str, f64, f64, f64)) -> f64| -> f64 {
        CLASSES.iter().map(|c| c.1 * pick(c)).sum()
    };
    let alone = mean(|c| c.2) / PROMPT_PER_SEC + mean(|c| c.3) / OUTPUT_PER_SEC;
    let together = SLOTS as f64 / (1.0 + SLOWDOWN_PER_EXTRA * (SLOTS - 1) as f64);
    speeds.iter().sum::<f64>() * together / alone
}

struct Sample {
    job: Job,
    outcome: String,
    queue_wait_ms: Option<f64>,
    ttft_ms: Option<f64>,
    total_ms: f64,
    tokens: u64,
    /// Seconds from the start of the run.
    end: f64,
}

async fn send(app: Router, start: Instant, job: Job, known_lengths: bool) -> Sample {
    tokio::time::sleep_until(start + job.arrival).await;
    let sent = Instant::now();
    let millis = |at: Instant| (at - sent).as_secs_f64() * 1000.0;

    // Four characters count as one token.
    let prompt = format!(
        "out={} {}",
        job.output_tokens,
        "abcd".repeat(job.prompt_tokens as usize)
    );
    let mut body = json!({
        "model": SIM_MODEL,
        "stream": true,
        "messages": [{ "role": "user", "content": prompt }]
    });
    if known_lengths {
        body["max_tokens"] = json!(job.output_tokens);
    }
    let request = Request::post("/v1/chat/completions")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()));
    let mut sample = Sample {
        job,
        outcome: "no_response".to_string(),
        queue_wait_ms: None,
        ttft_ms: None,
        total_ms: 0.0,
        tokens: 0,
        end: 0.0,
    };
    let response = match request {
        Ok(request) => app.oneshot(request).await.ok(),
        Err(_) => None,
    };
    if let Some(response) = response {
        sample.queue_wait_ms = response
            .headers()
            .get(QUEUE_WAIT_HEADER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok());
        if response.status().is_success() {
            sample.outcome = "cut_off".to_string();
            let mut events = response.into_body().into_data_stream();
            while let Some(Ok(bytes)) = events.next().await {
                let text = String::from_utf8_lossy(&bytes);
                if text.starts_with("data: [DONE]") {
                    sample.outcome = "ok".to_string();
                } else if text.contains("\"content\":\"x") {
                    sample.ttft_ms.get_or_insert_with(|| millis(Instant::now()));
                    sample.tokens += 1;
                } else if text.contains("\"error\"") {
                    sample.outcome = error_code(&bytes[b"data: ".len()..]);
                }
            }
        } else if let Ok(body) = response.into_body().collect().await {
            sample.outcome = error_code(&body.to_bytes());
        }
    }
    sample.total_ms = millis(Instant::now());
    sample.end = start.elapsed().as_secs_f64();
    sample
}

fn error_code(json: &[u8]) -> String {
    serde_json::from_slice::<Value>(json.trim_ascii())
        .ok()
        .and_then(|value| value["error"]["code"].as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown_error".to_string())
}

async fn run(variant: Variant, speeds: &[f64], rate: f64, seed: u64) -> Vec<Sample> {
    let backends: Vec<Arc<dyn InferenceBackend>> = speeds
        .iter()
        .enumerate()
        .map(|(worker, &speed)| {
            let profile = SimProfile {
                prompt_per_sec: PROMPT_PER_SEC,
                output_per_sec: OUTPUT_PER_SEC,
                speed,
                slots: SLOTS,
                slowdown_per_extra: SLOWDOWN_PER_EXTRA,
                jitter: 0.1,
            };
            Arc::new(SimBackend::new(profile, seed * 100 + worker as u64))
                as Arc<dyn InferenceBackend>
        })
        .collect();
    let config = Config {
        policy: variant.policy,
        costs: CostSettings {
            estimate: if variant.known_lengths {
                OutputEstimate::MaxTokens
            } else {
                OutputEstimate::Average
            },
            ..CostSettings::default()
        },
        max_in_flight: Some(SLOTS),
        queue_size: 100,
        queue_wait_timeout: Duration::from_secs(60),
        first_token_timeout: Duration::from_secs(120),
        request_timeout: Duration::from_secs(600),
        ..Config::default()
    };
    let app = router(AppState::with_workers(backends, config));
    let start = Instant::now();
    let tasks: Vec<_> = workload(seed, rate)
        .into_iter()
        .map(|job| tokio::spawn(send(app.clone(), start, job, variant.known_lengths)))
        .collect();
    let mut samples = Vec::with_capacity(tasks.len());
    for task in tasks {
        if let Ok(sample) = task.await {
            samples.push(sample);
        }
    }
    samples
}

/// Nearest-rank percentile.
fn percentile(mut values: Vec<f64>, p: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    values.sort_by(f64::total_cmp);
    let rank = (p / 100.0 * values.len() as f64).ceil() as usize;
    values[rank.clamp(1, values.len()) - 1]
}

const METRICS: [&str; 6] = [
    "ttft_p50_s",
    "ttft_p95_s",
    "total_p95_s",
    "queue_wait_p95_s",
    "failed_percent",
    "output_tokens_per_s",
];

fn measure(samples: &[Sample]) -> [f64; 6] {
    let counted = &samples[WARMUP.min(samples.len())..];
    let ok: Vec<&Sample> = counted.iter().filter(|s| s.outcome == "ok").collect();
    let ttft: Vec<f64> = ok.iter().filter_map(|s| s.ttft_ms).collect();
    let total = ok.iter().map(|s| s.total_ms).collect();
    let waits = ok.iter().filter_map(|s| s.queue_wait_ms).collect();
    let first = counted.first().map_or(0.0, |s| s.job.arrival.as_secs_f64());
    let last = counted.iter().map(|s| s.end).fold(first, f64::max);
    let tokens: u64 = ok.iter().map(|s| s.tokens).sum();
    [
        percentile(ttft.clone(), 50.0) / 1000.0,
        percentile(ttft, 95.0) / 1000.0,
        percentile(total, 95.0) / 1000.0,
        percentile(waits, 95.0) / 1000.0,
        100.0 * (counted.len() - ok.len()) as f64 / counted.len() as f64,
        tokens as f64 / (last - first),
    ]
}

/// Middle value, smallest and largest over the seeds.
#[derive(Debug, Clone, Copy)]
struct Spread {
    median: f64,
    min: f64,
    max: f64,
}

fn spread(mut values: Vec<f64>) -> Spread {
    values.sort_by(f64::total_cmp);
    Spread {
        median: values[values.len() / 2],
        min: values[0],
        max: values[values.len() - 1],
    }
}

struct Row {
    scenario: &'static str,
    load: f64,
    rate: f64,
    variant: &'static str,
    values: [Spread; 6],
}

/// The rule from section 1.4 of the design, for the workload-aware policy
/// against least in-flight. "Overlap a lot" means that one middle value lies
/// inside the other policy's range.
fn verdict(new: &Row, base: &Row) -> String {
    let ttft = (new.values[1], base.values[1]);
    let inside = |value: f64, range: Spread| (range.min..=range.max).contains(&value);
    if inside(ttft.0.median, ttft.1) || inside(ttft.1.median, ttft.0) {
        return "no clear difference".to_string();
    }
    let change = |i: usize| (new.values[i].median / base.values[i].median - 1.0) * 100.0;
    let mut failed = Vec::new();
    if change(1) > -10.0 {
        failed.push("p95 TTFT not 10% lower");
    }
    if new.values[4].median - base.values[4].median > 0.5 {
        failed.push("more failures");
    }
    if change(5) < -5.0 {
        failed.push("fewer tokens per second");
    }
    if change(2) > 10.0 {
        failed.push("higher p95 total time");
    }
    if failed.is_empty() {
        "WINS".to_string()
    } else {
        format!("does not win: {}", failed.join(", "))
    }
}

fn tables(rows: &[Row]) -> String {
    let mut out = String::new();
    for row_group in rows.chunk_by(|a, b| a.scenario == b.scenario && a.load == b.load) {
        let head = &row_group[0];
        let _ = writeln!(
            out,
            "\n### {}, {:.0}% load ({:.2} requests per second)\n",
            head.scenario,
            head.load * 100.0,
            head.rate
        );
        let _ = writeln!(
            out,
            "| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |"
        );
        let _ = writeln!(out, "|---|---|---|---|---|---|---|");
        for row in row_group {
            let _ = write!(out, "| {} |", row.variant);
            for v in row.values {
                let _ = write!(out, " {:.1} ({:.1}-{:.1}) |", v.median, v.min, v.max);
            }
            out.push('\n');
        }
        let find = |name: &str| row_group.iter().find(|row| row.variant == name);
        if let (Some(new), Some(base)) = (find("workload-aware"), find("least-in-flight")) {
            let _ = writeln!(
                out,
                "\nRule 1.4, workload-aware: **{}**.",
                verdict(new, base)
            );
        }
        if let (Some(new), Some(base)) = (
            find("workload-aware-known-lengths"),
            find("least-in-flight"),
        ) {
            let _ = writeln!(
                out,
                "Same rule with answer lengths known in advance: **{}**.",
                verdict(new, base)
            );
        }
    }
    out
}

/// Time to take and free a slot with 16 workers, in real microseconds.
async fn decision_time(variant: Variant) -> f64 {
    let profile = SimProfile {
        prompt_per_sec: PROMPT_PER_SEC,
        output_per_sec: OUTPUT_PER_SEC,
        speed: 1.0,
        slots: SLOTS,
        slowdown_per_extra: 0.0,
        jitter: 0.0,
    };
    let backends = (0..16)
        .map(|worker| Arc::new(SimBackend::new(profile, worker)) as Arc<dyn InferenceBackend>)
        .collect();
    let scheduler = Scheduler::with_policy(backends, SLOTS, 0, variant.policy.build());
    scheduler.ensure_checked().await;
    let times = (0..100_000)
        .filter_map(|_| {
            let start = std::time::Instant::now();
            let ticket = scheduler.enqueue(SIM_MODEL).ok()?;
            let taken = start.elapsed().as_secs_f64() * 1_000_000.0;
            drop(ticket);
            Some(taken)
        })
        .collect();
    percentile(times, 99.0)
}

#[tokio::main(flavor = "current_thread", start_paused = true)]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().ok_or("usage: bench <folder> <policy>...")?);
    let variants: Vec<Variant> = args
        .map(|name| variant(&name).ok_or(format!("unknown policy: {name}")))
        .collect::<Result<_, _>>()?;
    if variants.is_empty() {
        return Err("give at least one policy".into());
    }
    fs::create_dir_all(&folder)?;

    let mut raw = String::from(
        "scenario,load,policy,seed,request,class,arrival_s,prompt_tokens,output_tokens,\
         outcome,queue_wait_ms,ttft_ms,total_ms\n",
    );
    let mut rows = Vec::new();
    for (scenario, speeds) in SCENARIOS {
        for load in LOADS {
            let rate = load * capacity(&speeds);
            for &variant in &variants {
                let mut runs = Vec::new();
                for seed in SEEDS {
                    let samples = run(variant, &speeds, rate, seed).await;
                    for (number, s) in samples.iter().enumerate() {
                        let optional =
                            |v: Option<f64>| v.map_or(String::new(), |v| format!("{v:.0}"));
                        let _ = writeln!(
                            raw,
                            "{scenario},{load},{},{seed},{number},{},{:.3},{},{},{},{},{},{:.0}",
                            variant.name,
                            s.job.class,
                            s.job.arrival.as_secs_f64(),
                            s.job.prompt_tokens,
                            s.job.output_tokens,
                            s.outcome,
                            optional(s.queue_wait_ms),
                            optional(s.ttft_ms),
                            s.total_ms,
                        );
                    }
                    runs.push(measure(&samples));
                }
                rows.push(Row {
                    scenario,
                    load,
                    rate,
                    variant: variant.name,
                    values: std::array::from_fn(|i| spread(runs.iter().map(|r| r[i]).collect())),
                });
            }
        }
    }

    let mut decisions = String::from("\n## Time to choose a worker (16 workers, p99)\n\n");
    for &variant in &variants {
        let micros = decision_time(variant).await;
        let _ = writeln!(decisions, "- {}: {micros:.1} microseconds", variant.name);
    }

    let summary = json!({
        "simulated": true,
        "prompt_tokens_per_sec": PROMPT_PER_SEC,
        "output_tokens_per_sec": OUTPUT_PER_SEC,
        "assumed_slowdown_per_extra_request": SLOWDOWN_PER_EXTRA,
        "slots_per_worker": SLOTS,
        "requests_per_run": REQUESTS,
        "warmup_requests": WARMUP,
        "seeds": SEEDS,
        "results": rows.iter().flat_map(|row| {
            METRICS.iter().zip(row.values).map(move |(metric, v)| json!({
                "scenario": row.scenario, "load": row.load, "rate_per_sec": row.rate,
                "policy": row.variant, "metric": metric,
                "median": v.median, "min": v.min, "max": v.max,
            }))
        }).collect::<Vec<_>>(),
    });
    let mut csv = String::from("scenario,load,rate_per_sec,policy,metric,median,min,max\n");
    for row in &rows {
        for (metric, v) in METRICS.iter().zip(row.values) {
            let _ = writeln!(
                csv,
                "{},{},{:.4},{},{metric},{:.3},{:.3},{:.3}",
                row.scenario, row.load, row.rate, row.variant, v.median, v.min, v.max
            );
        }
    }
    let text = format!(
        "## Simulated results\n\nMiddle value of {} runs, with the range.\n{}{decisions}",
        SEEDS.len(),
        tables(&rows)
    );
    fs::write(folder.join("samples.csv"), raw)?;
    fs::write(folder.join("summary.csv"), csv)?;
    fs::write(
        folder.join("summary.json"),
        serde_json::to_string_pretty(&summary)?,
    )?;
    fs::write(folder.join("summary.md"), &text)?;
    println!("{text}");
    Ok(())
}
