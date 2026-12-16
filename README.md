# InferMesh

A gateway that sits in front of AI model servers, built to compare scheduling
policies fairly. The design is in [InferMesh_Design_v1.1.md](InferMesh_Design_v1.1.md).

Apps often send AI requests of very different sizes to a few model servers. InferMesh
queues them, picks a server, streams the answer back, and lets you compare routing policies.

```
client -> checks -> one bounded line -> policy -> model server
                                          |
            retries, circuit breaker, health checks, metrics
```

## Status

**Built:** chat requests with and without streaming, Ollama-style backends, health checks,
waiting line, three policies, simulator and comparison, retries, circuit breaker, API key,
metrics at `/metrics`, graceful shutdown, a web page and a speed test for real models.

On 16 December 2026, 50 tests passed on Windows 11 on Arm and one question was answered through
Magnitude. The web page and speed test were added afterwards and have run there with a real model.

**Result so far (simulated):** the workload-aware policy did not beat least in-flight. See
[the report](results/REPORT.md) and the [limitations](docs/limitations.md).

No licence has been chosen yet.

## Web page

Start the gateway and open <http://127.0.0.1:8080>. It has a chat, a dashboard and a
small speed test. It is built into the program; there is nothing else to install.

## Windows with Magnitude

Keep Magnitude running, then:

```powershell
.\examples\start-magnitude.ps1
```

It lists the models, asks which one to use and starts the gateway.

## Speed test with a real model

With the gateway running, in a second terminal:

```sh
cargo run --release --bin loadtest
```

It sends 20 requests with 1, 4 and 8 at once and writes `results/real/summary.md`.
Change this with `--requests`, `--concurrency "1,2"`, `--max-tokens` and `--out`.
To see what the gateway costs, measure the model server directly and through InferMesh:

```sh
cargo run --release --bin loadtest -- --direct http://127.0.0.1:10100/inference
```

It takes turns between the two and writes `results/compare/summary.md`. Give InferMesh at
least 4 slots (`INFERMESH_MAX_IN_FLIGHT=4`), or its waiting line is part of the difference.

When there are more requests than the model server can run, they wait in line: set
`INFERMESH_QUEUE_WAIT_SECS=300` on the gateway (the Magnitude script does this).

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
| `INFERMESH_API_KEY` | not set (at least 16 characters) |
| `INFERMESH_MAX_RETRIES` | `1` |
| `INFERMESH_BREAKER_FAILURES` | `3` |
| `INFERMESH_BREAKER_COOLDOWN_SECS` | `30` |
| `RUST_LOG` | `info` |
