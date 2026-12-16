# InferMesh

A gateway that sits in front of AI model servers, built to compare scheduling
policies fairly. The design is in [InferMesh_Design_v1.1.md](InferMesh_Design_v1.1.md).

## Status: phase 6

**Built:** request checks, error format, request states, backend interface, a fake
"echo" backend, an Ollama adapter, normal and streaming chat requests,
timeouts, graceful shutdown, several workers with health checks, and one
limited waiting line with a slot limit per worker, three routing policies, a
simulator and a comparison program.

**Result so far (simulated):** the workload-aware policy did not beat least
in-flight. See [the report](results/REPORT.md).

**Not built yet:** circuit breaker, retries, metrics,
benchmarks.

Tested on 16 December 2026 with Rust 1.100.1 on macOS: 43 tests pass, and the
format and Clippy checks are clean.

## Install Rust

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

## Test and run

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo run
```

In a second terminal:

```sh
curl http://127.0.0.1:8080/v1/chat/completions \
  -H 'content-type: application/json' \
  -d '{"model":"echo","messages":[{"role":"user","content":"hello"}]}'
```

## Use Ollama on the CPU

Ollama uses the Apple GPU by default. Make a CPU-only copy of the model once
(no new download):

```sh
printf 'FROM qwen3.5:4b\nPARAMETER num_gpu 0\n' > Modelfile
ollama create qwen-cpu:4b -f Modelfile
```

Start the gateway:

```sh
INFERMESH_BACKEND=ollama cargo run
```

Ask a short question in a second terminal:

```sh
curl http://127.0.0.1:8080/v1/chat/completions \
  -H 'content-type: application/json' \
  -d '{"model":"qwen-cpu:4b","max_tokens":20,"messages":[{"role":"user","content":"Say hello."}]}'
```

`ollama ps` should show `100% CPU`.

To receive the answer word by word, add `"stream":true` to the request and use
`curl -N`.

Press Ctrl-C to stop the gateway. Running requests get time to finish.

## Waiting line

Each worker runs a set number of requests (1 for Ollama). Others wait in line.
A full line, or too long a wait, gives `503` with the code `queue_full` or
`queue_timeout`. On a CPU an answer can take longer than the default wait of
10 seconds, so raise `INFERMESH_QUEUE_WAIT_SECS` if you send several requests
at once.

## Routing policies

Choose with `INFERMESH_POLICY`: `round-robin`, `least-in-flight` (default) or
`workload-aware`. To compare them on simulated workers, see
[the report](results/REPORT.md).

## Settings

| Variable | Default |
|---|---|
| `INFERMESH_BIND` | `127.0.0.1:8080` |
| `INFERMESH_MAX_BODY_BYTES` | `1048576` |
| `INFERMESH_DEFAULT_MAX_TOKENS` | `1024` |
| `INFERMESH_MAX_OUTPUT_TOKENS` | `4096` |
| `INFERMESH_REQUEST_TIMEOUT_SECS` | `300` |
| `INFERMESH_FIRST_TOKEN_TIMEOUT_SECS` | `60` (streaming) |
| `INFERMESH_IDLE_TIMEOUT_SECS` | `30` (streaming) |
| `INFERMESH_SHUTDOWN_DRAIN_SECS` | `30` |
| `INFERMESH_BACKEND` | `echo` (or `ollama`) |
| `INFERMESH_BACKEND_URL` | `http://127.0.0.1:11434` (several: separate with commas) |
| `INFERMESH_MAX_IN_FLIGHT` | `1` for Ollama, `8` for echo |
| `INFERMESH_QUEUE_SIZE` | `100` |
| `INFERMESH_QUEUE_WAIT_SECS` | `10` |
| `INFERMESH_HEALTH_INTERVAL_SECS` | `5` |
| `INFERMESH_MODEL` | `qwen-cpu:4b` |
| `INFERMESH_REASONING_EFFORT` | `none` (no thinking) |
| `INFERMESH_POLICY` | `least-in-flight` |
| `INFERMESH_INPUT_WEIGHT` | `0.2` (workload-aware) |
| `INFERMESH_OUTPUT_ESTIMATE` | `average` (or `max-tokens`) |
| `INFERMESH_DEFAULT_OUTPUT_TOKENS` | `128` |
| `INFERMESH_START_SPEED` | `20` tokens per second |
| `RUST_LOG` | `info` |
