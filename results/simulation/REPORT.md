# Routing comparison (simulated)

16 December 2026. **All results here are simulated.** No GPU, and no real multi-worker test.

## Answer

**The workload-aware policy did not beat least in-flight.** The rule was fixed before the first
run: workload-aware wins only if its p95 time to first token is at least 10% lower, failures are
at most 0.5 points higher, tokens per second at most 5% lower and p95 total time at most 10%
higher. It won none of the four cases: two ended as "does not
win" and two as "no clear difference". Knowing the answer lengths in advance did not make it
win either. Keep `least-in-flight` as the default.

## Setup

| Item | Value |
|---|---|
| Machine | Apple M1 Pro, 16 GB |
| Code | commit `214be8c`, Rust 1.100.1 |
| What ran | The real gateway code, with simulated model servers, in simulated time |
| Worker speed | Reads 100 and writes 27 tokens per second (measured with `qwen3.5:4b` on CPU) |
| Slowdown | Each extra running request makes all steps 50% slower (**assumed, not measured**) |
| Workers | 3, with 4 slots each; queue of 100, waiting at most 60 s |
| Requests | 60% short (50 in / 20 out), 30% medium (400 / 100), 10% long (2000 / 400), sizes ±30% |
| Arrivals | Random at a fixed average rate (open loop) |
| Runs | 5 seeds of 500 requests; the first 50 are not counted |
| Policies | `round-robin/1`, `least-in-flight/1`, `workload-aware/1` (input weight 0.2) |

The workload and the decision rule were written into the test program before the first run.
"Overlap a lot" was defined as: one middle value lies inside the other policy's range.

## Results

Each cell is the middle of 5 runs, with the range. TTFT is the wait for the first token.
Middle value of 5 runs, with the range.

### equal workers, 50% load (0.37 requests per second)

| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |
|---|---|---|---|---|---|---|
| round-robin | 1.0 (1.0-1.2) | 23.8 (22.3-26.4) | 45.1 (42.6-49.2) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 28.5 (25.1-29.6) |
| least-in-flight | 0.9 (0.8-1.0) | 22.0 (20.5-23.8) | 39.3 (37.3-42.4) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 28.4 (25.1-30.5) |
| workload-aware | 1.0 (1.0-1.2) | 26.3 (25.6-29.8) | 47.8 (41.9-50.2) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 28.0 (25.1-30.5) |
| workload-aware-known-lengths | 1.1 (1.0-1.3) | 29.7 (22.7-30.3) | 45.8 (39.6-51.7) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 28.5 (25.1-29.6) |

Decision, workload-aware: **does not win: p95 TTFT not 10% lower, higher p95 total time**.
Same rule with answer lengths known in advance: **does not win: p95 TTFT not 10% lower, higher p95 total time**.

### equal workers, 80% load (0.59 requests per second)

| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |
|---|---|---|---|---|---|---|
| round-robin | 1.7 (1.4-4.2) | 36.3 (31.4-45.6) | 64.0 (60.2-77.5) | 5.2 (0.0-10.7) | 0.0 (0.0-0.0) | 43.2 (39.9-45.3) |
| least-in-flight | 1.5 (1.2-2.3) | 33.3 (27.4-41.7) | 57.7 (49.1-74.7) | 3.8 (0.0-9.4) | 0.0 (0.0-0.0) | 43.3 (39.4-46.5) |
| workload-aware | 3.2 (1.4-4.5) | 37.0 (34.3-46.7) | 63.0 (60.6-81.8) | 7.7 (0.0-14.6) | 0.0 (0.0-0.0) | 43.2 (39.6-46.1) |
| workload-aware-known-lengths | 3.0 (1.5-4.3) | 39.1 (35.3-47.3) | 69.1 (60.8-77.0) | 5.9 (0.0-15.7) | 0.0 (0.0-0.0) | 42.9 (39.5-47.1) |

Decision, workload-aware: **no clear difference**.
Same rule with answer lengths known in advance: **no clear difference**.

### one half-speed worker, 50% load (0.31 requests per second)

| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |
|---|---|---|---|---|---|---|
| round-robin | 1.8 (1.6-2.3) | 26.8 (23.0-31.8) | 51.7 (44.7-54.8) | 0.0 (0.0-0.0) | 0.0 (0.0-0.4) | 23.0 (20.4-25.3) |
| least-in-flight | 1.2 (1.1-1.5) | 24.6 (21.2-27.8) | 44.1 (40.9-46.5) | 0.0 (0.0-0.0) | 0.0 (0.0-0.2) | 23.5 (20.7-25.0) |
| workload-aware | 1.3 (1.2-1.5) | 27.6 (25.0-33.2) | 48.1 (46.9-54.3) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 23.7 (20.9-25.2) |
| workload-aware-known-lengths | 1.8 (1.5-1.9) | 26.3 (24.3-32.7) | 46.0 (41.7-51.7) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | 23.6 (20.9-25.3) |

Decision, workload-aware: **no clear difference**.
Same rule with answer lengths known in advance: **no clear difference**.

### one half-speed worker, 80% load (0.49 requests per second)

| Policy | TTFT p50 s | TTFT p95 s | Total p95 s | Queue p95 s | Failed % | Tokens/s |
|---|---|---|---|---|---|---|
| round-robin | 3.1 (2.0-3.6) | 44.7 (28.1-46.3) | 73.1 (53.7-77.6) | 7.1 (0.0-13.4) | 0.2 (0.0-0.4) | 34.3 (30.8-38.2) |
| least-in-flight | 2.7 (1.9-3.0) | 35.5 (27.7-44.7) | 63.7 (51.5-78.4) | 5.3 (0.0-12.8) | 0.0 (0.0-0.0) | 34.4 (32.7-39.1) |
| workload-aware | 3.0 (1.8-4.5) | 45.2 (37.8-50.5) | 73.2 (66.5-76.3) | 8.9 (0.0-11.8) | 0.0 (0.0-0.2) | 36.5 (32.9-38.7) |
| workload-aware-known-lengths | 3.4 (2.1-3.8) | 41.6 (36.2-46.9) | 68.6 (63.9-79.5) | 4.4 (0.0-13.4) | 0.0 (0.0-0.2) | 36.3 (33.1-39.3) |

Decision, workload-aware: **does not win: p95 TTFT not 10% lower, higher p95 total time**.
Same rule with answer lengths known in advance: **no clear difference**.

## Time to choose a worker (16 workers, p99)

- round-robin: 0.4 microseconds
- least-in-flight: 0.4 microseconds
- workload-aware: 0.4 microseconds
- workload-aware-known-lengths: 0.4 microseconds

## Why it loses (exploratory)

These runs were made **after** seeing the results, to find the cause. They are not part of the
comparison above. Numbers are p95 TTFT in seconds, least in-flight / workload-aware.

| Case | Official | No speed learning | No slowdown from shared work |
|---|---|---|---|
| Equal workers, 50% | 22.0 / 26.3 | 22.0 / 23.7 | 19.3 / 19.4 |
| Equal workers, 80% | 33.3 / 37.0 | 33.3 / 36.9 | 20.2 / 20.1 |
| Half-speed worker, 50% | 24.6 / 27.6 | 24.6 / 30.7 | 20.3 / 19.1 |
| Half-speed worker, 80% | 35.5 / 45.2 | 35.5 / 44.8 | 21.1 / 21.6 |

(Without slowdown the capacity is higher, so those runs also use higher request rates.)

- The score counts unfinished **tokens**, not running **requests**. In this simulator every
  running request slows the others, so a worker with many small requests looks cheap but is slow.
- Without that slowdown the two policies are about equal.
- Speed learning is not the main cause.

## Limits

- The slowdown value decides the outcome, and it is assumed. Measure it before trusting this.
- p95 TTFT is mostly the time the long prompts take to be read (about 20 s), which routing
  cannot remove.
- Real Ollama runs one request at a time by default, so these 4-slot workers differ from the measurement machine.
- Gateway overhead was measured separately (see [benchmarks](../../docs/benchmarks.md)). Time
  between tokens was not measured.
- Not simulated: worker timeouts, resets and crashes.

## Run it again

```sh
RUST_LOG=off cargo run --release --bin bench -- results/simulation/workload-aware \
  round-robin least-in-flight workload-aware workload-aware-known-lengths
```

It writes `summary.md`, `summary.csv`, `summary.json` and `samples.csv` (one row per request).
The two simple policies gave identical summaries in two separate runs.
