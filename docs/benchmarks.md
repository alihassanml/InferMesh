# Benchmarks

## On a real GPU

Measured on 16 December 2026.

| | |
|---|---|
| Computer | Windows 11 on Arm, NVIDIA RTX Spark N1X, 16 GB GPU memory |
| Model server | Magnitude |
| Model | A community 4B model based on Qwen3.5, 8-bit |
| Answers | Up to 64 tokens (about 30 on average) |
| Load | One model server |

**What InferMesh adds.** The same load was sent straight to the model server and through
InferMesh, taking turns, 3 rounds of 20 requests each way, with 4 slots.

```mermaid
xychart-beta
    title "Median time to first token (ms), lower is better"
    x-axis ["direct, 1 at once", "InferMesh, 1 at once", "direct, 4 at once", "InferMesh, 4 at once"]
    y-axis "milliseconds" 0 --> 160
    bar [42, 44, 136, 142]
```

| At once | Path | OK | Failed | First token p50 / p95 (ms) | Total p50 / p95 (ms) | Tokens/s |
|---:|---|---:|---:|---:|---:|---:|
| 1 | direct | 60 | 0 | 42 / 133 | 337 / 846 | 70.7 |
| 1 | InferMesh | 60 | 0 | 44 / 145 | 338 / 880 | 67.4 |
| 4 | direct | 60 | 0 | 136 / 570 | 1031 / 3359 | 75.3 |
| 4 | InferMesh | 60 | 0 | 142 / 587 | 1023 / 2984 | 80.2 |

InferMesh added about **2 ms** to the median first token with one request at a time, and
about **6 ms** with four. The second number ranged from -5 to +33 ms between rounds, so it
may be chance. All 240 requests succeeded.

**How many slots.** With one slot, extra requests wait in InferMesh. With four, the model
server works on them together.

```mermaid
xychart-beta
    title "Median time to first token with 4 requests at once (ms)"
    x-axis ["1 slot", "4 slots"]
    y-axis "milliseconds" 0 --> 1500
    bar [1368, 108]
```

| At once | 1 slot: first token / total (ms) | 1 slot: tokens/s | 4 slots: first token / total (ms) | 4 slots: tokens/s |
|---:|---:|---:|---:|---:|
| 1 | 74 / 441 | 59.5 | 44 / 299 | 69.0 |
| 4 | 1368 / 1606 | 66.9 | 108 / 1033 | 72.5 |
| 8 | 2846 / 3089 | 66.6 | 1701 / 3032 | 67.9 |

These are medians of separate single runs of 20 requests, so treat small differences as
chance: even one request at once, which the setting does not affect, changed. With four slots
the slowest requests took longer (p95 total with 4 at once: 3324 ms against 2251 ms).

Token counts are counted as pieces of the answer, so they are approximate.

## Routing comparison, simulated

**The workload-aware policy did not beat least in-flight.** This used the real gateway code
with simulated servers, 3 workers and 5 runs for each case.

| Case | p95 time to first token: round-robin | least in-flight | workload-aware |
|---|---:|---:|---:|
| Equal servers, 50% load | 23.8 s | 22.0 s | 26.3 s |
| Equal servers, 80% load | 36.3 s | 33.3 s | 37.0 s |
| One half-speed server, 50% load | 26.8 s | 24.6 s | 27.6 s |
| One half-speed server, 80% load | 44.7 s | 35.5 s | 45.2 s |

The simulator assumes that each extra running request slows the others by 50%. That number
was not measured, and it decides the outcome. Details are in [the report](../results/simulation/REPORT.md).

## Run your own

### Speed test

With the gateway running, in a second terminal:

```sh
cargo run --release --bin loadtest
```

It sends 20 requests with 1, 4 and 8 at once and writes `results/real/summary.md`.
Change this with `--requests`, `--concurrency "1,2"`, `--max-tokens` and `--out`. When there
are more requests than slots, set `INFERMESH_QUEUE_WAIT_SECS=300` on the gateway (the
Magnitude script does this).

To compare with the model server directly:

```sh
cargo run --release --bin loadtest -- --direct http://127.0.0.1:10100/inference
```

This writes `results/compare/summary.md`. Give InferMesh at least 4 slots, or its waiting
line is part of the difference.

### Routing simulation

```sh
cargo run --release --bin bench -- results/my-run round-robin least-in-flight workload-aware
```

The output of these programs is written under `results/` and is not tracked by Git.
