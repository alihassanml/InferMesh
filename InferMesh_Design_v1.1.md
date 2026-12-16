# INFERMESH

**Technical design, research summary, test plan and build instructions**

An open-source AI inference gateway and test lab that understands the workload.

Version 1.1 | 14 December 2026 | Status: proposed design. It still needs a repository audit and real measurements.

> **Important:** this document describes goals and requirements that can be tested. It does **not** say that one computer can serve one million real AI requests.

---

## What changed from version 1.0

| # | Problem in 1.0 | Fix in 1.1 | Section |
|---|---|---|---|
| 1 | The "smart" policy might act like a simple one. | It now counts the **tokens of work** waiting on each worker, and each worker's speed. | 1.2, 7.4, 7.5 |
| 2 | It was not clear where requests wait. | One queue, in the gateway. Each worker has a limit. | 4.1, 7.6 |
| 3 | The fake backend could not compare policies. | A simulator that gets slower when busy. | 11.3 |
| 4 | No clear rule for "who won". | One main score and fixed limits. | 1.4 |
| 5 | Similar Rust tools were missing. | SMG and vLLM Router added. Main value is now the fair test. | 2 |
| 6 | The tests were not fully fair. | Same-size overhead test. Caching recorded. | 11.5, 11.6 |
| 7 | An older test tool. | AIPerf replaces GenAI-Perf. | 5, 19 |
| 8 | Two different build orders. | One build order. No day-by-day promise. | 13, 17.2 |
| 9 | Missing details. | Limits, timeouts, 429 or 503, users and thinking tokens. | 6, 7.6, 7.9, 11.2 |
| 10 | We have no GPU. | **CPU only.** GPU and vLLM tests are removed. | 11, 13, 14 |

**Please check these choices.** They are proposals made in this version, not facts:

- All numbers in sections 1.4, 7.6 and 7.9 are **starting values**.
- The first release has **no tenants** (no separate customer accounts) and **no priority classes**. Fairness work moves to a later phase.
- One OpenAI-compatible backend adapter is used for Ollama.

---

## Contents

1. Summary and main idea
2. Research and other tools
3. Problem, goals and non-goals
4. System design and request path
5. Technology choices
6. Functional requirements
7. Scheduler design
8. API contracts
9. Request lifecycle and failures
10. Security and safety
11. Metrics and benchmarks
12. Testing and acceptance
13. Build plan
14. Deployment and environments
15. Performance and the "million users" rule
16. GitHub quality and release
17. Instructions for coding agents
18. Risks and decisions
19. Links

---

## How to use this document

This is the main design document for InferMesh. A coding agent must read it before changing code, and follow its acceptance rules. If a detail is missing, the agent must read the current official documentation, choose the simplest safe design, write down the decision, and add tests. It must never invent performance results or quietly replace a requirement with a shortcut.

| Item | Decision |
|---|---|
| Working name | InferMesh (check that the name is free and legal before public use) |
| Main purpose | Build and measure workload-aware scheduling in front of existing LLM servers |
| Main language | Rust for the gateway, scheduler, request lifecycle and control APIs |
| Model execution | External backend. **CPU only, no GPU.** Ollama for real answers; a simulator for policy tests |
| First development machine | MacBook Pro, Apple M1 Pro, 16 GB memory (checked, see 14.1) |
| Main result | A working open-source system with repeatable benchmarks, tests, documents and honest limits |
| Not a goal | Rebuilding model kernels, GPU runtimes, a full agent framework, or every feature of large platforms |

---

## 1. Summary and main idea

InferMesh sits in front of one or more AI model servers. It accepts OpenAI-compatible requests, decides whether to accept them, holds them in a queue, sends each one to a worker, streams the answer back, and records measurements.

Its main value is a **fair and repeatable test** that shows the trade-offs between scheduling policies. It must be useful even with only one local model. Ollama on the Mac is good for checking that things work. It shows CPU speed on this machine only.

### 1.1 The idea

Accepting many connections is not the hard part. The hard part is deciding which work to accept, where to run it, in what order, and how to keep quality good when the workers are full.

### 1.2 Research question (changed)

> When requests have very different sizes, does sending each one to the worker with the **least outstanding tokens** give a lower wait for the first token than sending it to the worker with the **fewest requests**, at the same request rate, without more errors or large extra cost?

"Outstanding tokens" means the work a worker still has to do.

**It is possible that the answer is no.** The model server already manages its own work. A "no" with good evidence is still a valid result and must be published.

### 1.3 The project works when

- A developer can start the gateway and a local backend with documented commands.
- A client can send normal and streaming chat requests through the gateway.
- The gateway checks worker health and never sends work to an unhealthy worker.
- At least three routing policies can be selected in configuration and compared with the same workload.
- The benchmark records time to first token, total time, time between tokens, request rate, token rate, errors, timeouts and resource use.
- Tests cover queue limits, cancellation, worker failure, slow clients, retries and bad requests.
- Results include raw data, hardware, software versions, model, prompt sizes, load and test length.
- Documents never mix up simulated clients with real AI work, and never show a target as a measured result.

### 1.4 How we decide who won (new)

Write these down **before** the first comparison. Do not change them after seeing results.

**Main score:** p95 time to first token (p95 TTFT) at a fixed request rate. "p95" means 95 out of 100 requests were faster than this.

**The workload-aware policy wins only if all of these are true, compared with least in-flight:**

| Check | Starting limit |
|---|---|
| p95 TTFT | at least 10% lower |
| Errors plus rejections | no more than 0.5 percentage points higher |
| Output tokens per second | no more than 5% lower |
| p95 total time | no more than 10% higher |

**The gateway itself must be cheap (all policies):**

| Check | Starting limit |
|---|---|
| Time to choose a worker (p99) | under 1 ms |
| Extra TTFT compared with calling the backend directly (p95, one worker) | under 10 ms |

Run each setup at least 5 times. Report the middle value and the range. If the ranges overlap a lot, the result is "no clear difference".

---

## 2. Research and other tools

Good tools already exist. InferMesh must work with inference engines, not replace them. It must not claim that routing, batching, cache-aware routing, autoscaling or dashboards are new ideas.

| Tool | Strengths | What it means for InferMesh |
|---|---|---|
| **SMG** (Shepherd Model Gateway, from the SGLang gateway line) | Rust gateway, many routing policies including least-load and cache-aware, several backends | **Closest competitor.** Study it first. |
| **vLLM Router** | Rust load balancer for vLLM, forked from the SGLang gateway: cache affinity, retries, circuit breakers, metrics | **Close competitor.** Study its design. |
| vLLM | Production model serving, OpenAI-compatible API, continuous batching, metrics | Not used in this project. Learn from its design. |
| NVIDIA Dynamo | Distributed inference, smart and cache-aware routing, split prefill and decode | Study its router, scheduler and metrics design. |
| llm-d | Kubernetes serving stack with queueing, fair sharing and cache-aware routing | Do not copy its Kubernetes-first scope. |
| SGLang | Fast serving with prefix caching | Possible later backend. |
| Ray Serve LLM | Distributed serving, scaling, backpressure | Possible later comparison. |
| Ollama | Easy local models and local API | Our only real backend. Run it on CPU. |
| Locust / AIPerf | Load generation and LLM measurements | Use existing tools. Write custom code only where needed. |

**Still to check in the audit:** LiteLLM, the Kubernetes Gateway API Inference Extension and Envoy AI Gateway.

### 2.1 What makes InferMesh different (changed)

"A small Rust gateway without Kubernetes" is **not enough** by itself. The main points are now:

1. A **fair, repeatable test** of scheduling policies with mixed request sizes. Anyone can run it again.
2. Clear decisions: each policy explains why it chose a worker.
3. A clear split between simulated clients, offered rate, accepted requests, active generations and finished work.
4. Reports that include failed runs and trade-offs.
5. A small gateway that is easy to run and read.

This is a proposal, not a promise that no other project does it. Before public launch, check other repositories and write a short comparison table with links, date checked, overlaps and gaps.

---

## 3. Problem, goals and non-goals

### 3.1 Problem

AI requests differ a lot in length, urgency and timeouts. Simple load balancing can send work to a full worker. Unlimited queues turn overload into very long waits. Careless retries repeat expensive work. Benchmarks can mislead when the load is not controlled. InferMesh makes these behaviours visible, configurable and testable.

### 3.2 Goals

- A stable OpenAI-compatible chat API for the supported fields.
- Normal and streaming answers, detection of disconnected clients, and cancellation where the backend allows it.
- Changeable policies: round robin, least in-flight, workload-aware.
- Limits on all queues and memory. Reject work instead of storing it without limit.
- Liveness, readiness, worker health, metrics and structured logs.
- An asynchronous core with no blocking work on Tokio runtime threads.
- Repeatable benchmarks with raw results.
- Run on CPU only: Ollama for real answers, the simulator for policy tests.

### 3.3 Not goals for the first release

- A new inference engine or GPU library.
- A general AI agent framework, or an agent that changes its own production system.
- One million active generations on one server.
- Automatic multi-cloud setup or a Kubernetes operator.
- Distributed KV-cache management, split prefill and decode, or GPU memory control.
- A web dashboard before the APIs, metrics and data are reliable.
- Semantic response caching. Similar prompts are not the same, and shared caches can leak data.
- Tenants and priority classes (moved to later).

---

## 4. System design and request path

The design is modular. The first version is **one Rust process** plus model backends. Parts are separated by code interfaces, not by network services.

| Stage | Job | Rule that must always be true |
|---|---|---|
| 1. Client | SDK, app or load generator | The gateway creates a request ID if the client gives none |
| 2. Rust HTTP gateway | Read and check the request, authenticate, limit size, set deadline | Bad or too large requests fail before the queue |
| 3. Request normalizer | Turn the request into an internal envelope | Keep supported fields. Clearly reject unsupported ones |
| 4. Admission controller | Check limits, queue space and deadlines | Every accepted request ends with exactly one result |
| 5. Scheduler | Wait for a free slot, then choose a worker | Never choose an unhealthy or wrong worker |
| 6. Backend adapter | Call the backend, stream the answer, map errors, cancel | Backend-specific code stays here |
| 7. Model worker | Ollama, simulator | The engine does tokenizing, batching and GPU work |
| 8. Response path | Send chunks to the client, close resources | Memory buffers have a limit |
| 9. Telemetry | Metrics, traces, logs | No full prompts by default. Never block generation |
| 10. Benchmark controller | Create load, label runs, compare | A result needs workload, environment and versions |

### 4.1 Request path (changed)

```
Client / load generator
        |
        v
Rust HTTP gateway (Axum + Tokio)
        |
        +--> checks / authentication / request ID / deadline
        |
        v
Admission controller -----> reject with 429 or 503 and a reason
        |
        v
ONE bounded queue in the gateway
        |   (a request waits here until a worker has a free slot)
        v
Policy: round-robin | least-in-flight | workload-aware
        |   (chooses only among workers with a free slot)
        v
Backend adapter / worker registry
        |
        +------ Ollama (local development)
        +------ Simulator (policy tests without a GPU)
        |
        v
Streaming answer to client
        |
        +--> metrics, traces, logs
        +--> saved benchmark results and reports
```

### 4.2 First setup

Phase 1 is one process with in-memory limited queues and configured backend addresses. Later, several gateway copies can run behind a load balancer. Shared state moves to a store only when needed. Do not add Kafka, NATS, Kubernetes or distributed consensus just to look advanced.

The chat path needs no message broker. A durable queue only makes sense for a separate batch-job API, after interactive serving works. Redis may later share rate limits. PostgreSQL may store experiment data. Neither should sit in the token-streaming path.

---

## 5. Technology choices

| Area | First choice | Reason and limit |
|---|---|---|
| Language | Rust stable | Safe, predictable and strong for networking. Fix a minimum version. |
| HTTP server | Axum + Tokio + Tower | Common Rust stack. Keep framework types at the HTTP edge. |
| Serialization | Serde + serde_json | Typed requests, responses and configuration. |
| HTTP client | A maintained async Rust client | Must support streaming, timeouts, connection reuse and cancellation. |
| Metrics | Prometheus endpoint; OpenTelemetry traces if useful | Few label values. Check crate maturity before fixing versions. |
| Model backend | Ollama on CPU | `qwen3.5:4b` is already downloaded. |
| Load testing | **AIPerf** for LLM measurements and fixed request rate; Locust for user and session patterns | GenAI-Perf is being phased out. Locust users wait for answers by default, so it is weak for overload tests. |
| Storage | None for serving. PostgreSQL later if needed | Storage must never block streaming. |
| Cache | No semantic cache; Redis optional later | Correctness and isolation first. |
| Deployment | Local process and Docker; Kubernetes only if needed | Users must not need a cluster. |

### 5.1 Why not write the model server in Rust?

The new work here is the gateway, scheduler and test method. vLLM and SGLang already do model execution and batching well. Rebuilding them would multiply the work and make comparison harder.

### 5.2 Why not FastAPI for the core?

FastAPI is fine for many services, but a goal of this project is a Rust control and data path. Rust is not automatically faster from start to end, because model generation often takes most of the time. Measure gateway cost and scheduler effect separately.

### 5.3 Ollama on CPU (changed)

Ollama is the only real model backend. It offers an OpenAI-compatible endpoint, so write **one OpenAI-compatible adapter**. Other servers can use the same interface later.

This project runs on **CPU only**. See 14.2 for how to make Ollama use only the CPU.

---

## 6. Functional requirements

| ID | Requirement | How we know it works |
|---|---|---|
| FR-001 | OpenAI-compatible request path | `POST /v1/chat/completions` for the supported fields; `GET /v1/models` if it can be accurate |
| FR-002 | Streaming | Support `stream=false` and `stream=true`, correct SSE chunks and final marker |
| FR-003 | Request IDs | Create a unique ID if missing; put it in response headers and logs |
| FR-004 | Request checks | Check roles, required fields, body size, parameters and token limits |
| FR-005 | Worker registry | Load workers from configuration; track health, models, limit and last status |
| FR-006 | Routing policies | Round robin, least in-flight and workload-aware behind one interface |
| FR-007 | Limited admission | Limits on active requests, queue size, queue wait and deadline, with overload response |
| FR-008 | Backpressure | No unlimited buffering; slow down upstream reads when the client is slow |
| FR-009 | Timeouts | Separate connect, queue wait, first token, idle stream and total timeouts |
| FR-010 | Cancellation | On disconnect, stop, cancel the backend if possible, free the slot exactly once |
| FR-011 | Safe retries | Retry only before the answer starts, and only for temporary errors |
| FR-012 | Health endpoints | Separate liveness and readiness; not ready when no worker can serve |
| FR-013 | Metrics | Counts, times, queue, active requests, health, status, streaming and tokens |
| FR-014 | Configuration | Check at startup, document defaults, allow environment overrides, give useful errors |
| FR-015 | Benchmarks | Save configuration and raw samples; write JSON and CSV |
| FR-016 | Privacy | Do not log prompts or answers by default; debugging is opt-in with a warning |
| FR-017 | Graceful shutdown | Stop new requests, mark not ready, wait, cancel the rest, exit |
| FR-018 | Error contract | Stable error codes for bad input, overload, timeout, backend down and internal error |
| FR-019 | Model match | Never send a request to a worker that cannot serve the model or feature |
| FR-020 | Documentation | Local setup, CPU-only setup, configuration, load tests, troubleshooting, limits, repeating results |

---

## 7. Scheduler design

### 7.1 Principle

Start with policies that are easy to explain and measure. The scheduler returns the chosen worker **and the reason**. No machine-learning model in the first version.

### 7.2 Internal request envelope

Each accepted request has: request ID, API key identity if authentication is on, model, messages or backend data, streaming flag, maximum output tokens, **input token estimate**, **output token estimate**, deadline, queue entry time, cancellation token, trace data and idempotency key if used. Never copy prompt text into logs or metric labels.

### 7.3 Worker state

For each worker: address, models, backend type, readiness, last health check, active requests, **maximum active requests**, **outstanding tokens**, **speed estimate**, recent error rate, and cooldown after repeated failures. Treat old data as uncertain. Spread health checks randomly in time and keep them limited.

### 7.4 Policies (changed)

A worker is **eligible** if it is healthy, serves the model, is not in cooldown and has a free slot. All policies choose only from eligible workers.

| Policy | How it chooses | Good at | Weak at |
|---|---|---|---|
| Round robin | Takes workers in turn | Very simple | Ignores size, speed and load |
| Least in-flight | Fewest active requests; fixed tie-break | Simple and reacts to load | A short and a very long request count the same |
| Workload-aware | Lowest expected finish time, based on outstanding tokens and worker speed | Handles mixed sizes and different worker speeds | Wrong estimates can make it worse |

### 7.5 Workload-aware score (changed)

**Cost of one request, in tokens:**

```
cost(request) = input_weight * input_tokens + expected_output_tokens
```

**Score of one worker:**

```
score(worker, request) = (outstanding_tokens(worker) + cost(request)) / speed(worker)
```

Choose the lowest score. If two are equal, use a fixed tie-break.

| Term | Meaning | First method |
|---|---|---|
| `input_weight` | How expensive an input token is compared with an output token | Setting; start at 0.2 and measure |
| `input_tokens` | Size of the prompt | Backend tokenizer if easy; else characters / 4, marked as an estimate |
| `expected_output_tokens` | Guess of answer length | Average of recent answers for this model, never more than the request's maximum. With no history, use a configured default |
| `outstanding_tokens` | Work not finished on this worker | Add cost on dispatch; reduce as tokens arrive; remove the rest when the request ends |
| `speed` | Tokens per second of this worker | Moving average of measured speed; start from a configured value |

**What this does and does not do:**

- If all workers have the same speed, `cost(request)` is the same for every worker. The policy then picks the worker with the **least outstanding tokens**. That is the main idea being tested.
- If speeds differ, the size of the new request also changes the choice.
- Errors do not go into the score. A failing worker is removed by the circuit breaker (7.7).
- There is no cache affinity in the first release. Add it only if the backend reports real cache state. Similar prompts do not prove a cache hit.

In the simulator, also run a test where the true output length is known. This shows how much better the policy could be with perfect guesses.

Record the score parts and chosen worker in a trace event, not in metric labels. Give each policy a version number and record it in every experiment.

### 7.6 Queue, limits and overload (changed)

**There is one queue, inside the gateway.** It is first in, first out. A request leaves it when an eligible worker has a free slot.

**The limit per worker (`max_in_flight`) is very important.** If it is too high, requests wait inside the model server and the gateway policy has little effect. If it is too low, the worker is idle. Test several values (simulator: 4, 8, 16, 32; Ollama on CPU: 1, 2, 4) and use the **same value for all policies** in a comparison.

**429 or 503:**

| Code | Use when |
|---|---|
| 429 | This client is over its own limit (rate or number of requests) |
| 503 | The system cannot take the work: queue full, queue wait too long, or no healthy worker |

Add `Retry-After` only when there is a good estimate.

Later, after first-in-first-out is correct and tested: priority classes and fair queueing. Low priority work must still make progress, and clients must not be able to raise their own priority beyond server rules.

### 7.7 Retries and circuit breaker

Retries can add load during an outage. Retry only a few times, with growing random delays, inside the original deadline, and only for temporary errors. **Never retry after streaming has started.** After repeated connection failures, mark the worker unavailable for a time and test it again slowly. Unit-test every state change.

### 7.8 Cancellation and counting

Each accepted request adds to the counters once and subtracts once, in every case: success, error, timeout, crash, disconnect or shutdown. Use a guard (RAII) pattern. Stress-test for leaked slots and negative counts. This applies to the token count too. A backend without cancellation may keep generating; report this honestly.

### 7.9 Starting limits and timeouts (new)

All are configurable. Change them after measuring.

| Setting | Starting value |
|---|---|
| Maximum request body | 1 MB |
| Default maximum output tokens | 1024 |
| `max_in_flight` per worker | Simulator: 8. Ollama: 1 |
| Queue size | 100 |
| Queue wait timeout | 10 s |
| Connect timeout | 2 s |
| First token timeout | 60 s (a CPU is slow: measure, and raise it if needed) |
| Idle stream timeout | 30 s |
| Total request timeout | 300 s |
| Retries | at most 1 |
| Shutdown drain time | 30 s |

---

## 8. API contracts

### 8.1 First external API

| Endpoint | Purpose | Behaviour |
|---|---|---|
| `POST /v1/chat/completions` | Chat | OpenAI-compatible subset, JSON and SSE streaming |
| `GET /v1/models` | List models | Only models that can really be routed; say if names are aliases |
| `GET /health/live` | Liveness | Process is running |
| `GET /health/ready` | Readiness | At least one usable backend and startup checks passed |
| `GET /metrics` | Prometheus | Limited number of labels |
| `GET /admin/workers` | Worker status | Optional, protected; never public without authentication |
| `GET /admin/config` | Active configuration | Optional, protected; secrets hidden |

### 8.2 OpenAI compatibility

Support only fields that work from start to end: `model`, `messages`, `stream`, `temperature`, `top_p`, `max_tokens` (or the current equivalent), stop sequences if supported, and request IDs. Check the exact names against the current Ollama API. Return a clear 400 for unsupported fields if ignoring them could change the result.

For streaming, use server-sent events with the correct content type, correct JSON chunks, final marker and flushing. After headers are sent, do not try to send a second HTTP error.

### 8.3 Backend adapter contract

An adapter must support: capabilities, health check, model check, send request, stream events, cancel when possible, and optional metrics. The scheduler depends on this interface, not on one model server.

```rust
trait InferenceBackend {
    async fn health(&self) -> HealthStatus;
    async fn capabilities(&self) -> BackendCapabilities;
    async fn models(&self) -> Result<Vec<ModelDescriptor>, BackendError>;
    async fn generate(
        &self,
        request: BackendRequest,
        cancel: CancellationToken
    ) -> Result<BackendStream, BackendError>;
}
```

This is only an idea, not code to copy. Choose a currently supported async trait pattern and check crate and compiler versions.

### 8.4 Error format

```json
{
  "error": {
    "message": "No healthy worker is available for the requested model.",
    "type": "service_unavailable",
    "code": "no_eligible_worker",
    "request_id": "req_..."
  }
}
```

Keep this format stable. Never send clients stack traces, file paths, passwords or raw backend errors.

---

## 9. Request lifecycle and failures

### 9.1 States

```
RECEIVED
  -> VALIDATING    (can end in REJECTED: invalid / unauthorized / too large)
  -> ADMITTED      (can end in REJECTED: over limit / queue full)
  -> QUEUED        (can end in TIMED_OUT: waited too long)
  -> DISPATCHED
  -> STREAMING
  -> SUCCEEDED

Any state that is not final may also go to:
  FAILED | TIMED_OUT | CANCELLED | SHUTTING_DOWN
```

Rules:

- Every request reaches exactly one final state.
- Queue places and worker slots are freed exactly once.
- Retry only by clear rules and before the answer starts.
- Metrics separate queue wait, backend wait, first token time and total time.

### 9.2 Saving data

Keep active requests in memory. Save benchmark data and results. If background jobs are added later, store their state: queued, running, succeeded, failed, cancelled, expired. Do not promise saved answer history in the first release.

### 9.3 Database and cache rules

- PostgreSQL, if added: experiment data, configuration copies, totals and job records.
- Redis, if added: shared rate counters and short-lived data, with expiry times and failure behaviour.
- Do not stream tokens through a database.
- Never share cached private answers between customers. Any future cache needs exact keys, access rules, expiry, model and configuration identity, and opt-in.
- If telemetry storage fails, keep serving, unless a written rule requires stopping.

---

## 10. Security and safety

- Listen on `localhost` by default. Public access must be turned on explicitly.
- Never expose Ollama admin endpoints to the internet without protection.
- Add API key authentication before any public use. Store a secure hash or use a secret manager. Never commit secrets.
- Limit body size, input tokens, output tokens, requests per key, deadlines and rate.
- Treat model names, backend addresses, headers and configuration as untrusted. Block forwarding to any address chosen by a user (SSRF).
- Protect admin endpoints.
- Use TLS at the public edge. Do not claim internal encryption unless configured.
- Remove authorization headers and secrets from logs. No prompt or answer content by default.
- Never use prompts, request IDs, user IDs, full URLs or model text as metric labels.
- Fix dependency versions and check vulnerabilities and licences. Check model licences separately.
- Define shutdown and drain behaviour.
- Document that local defaults are not safe for production.

**Several customers (later):** start with identity, per-customer limits and separated data. Full roles, billing and dashboards are outside the first release. No customer may ever see another's prompts or answers.

---

## 11. Metrics and benchmarks

### 11.1 Required metrics

| Metric | Meaning |
|---|---|
| `requests_total` | Count by route, result, backend and policy |
| `request_duration_seconds` | Total time; report p50, p90, p95, p99, max |
| `queue_wait_seconds` | From admission to dispatch |
| `time_to_first_token_seconds` | From request arrival to first output token |
| `time_to_first_answer_token_seconds` | Same, but thinking tokens are not counted |
| `inter_token_latency_seconds` | Time between tokens, where available |
| `input_tokens_total`, `output_tokens_total` | Backend counts if available; mark estimates |
| `request_throughput` | Successful requests per second |
| `output_token_throughput` | Output tokens per second |
| `active_requests` | Accepted requests now active |
| `queue_depth` | Requests waiting; must stay limited |
| `outstanding_tokens` | Unfinished work per worker |
| `backend_errors_total` | By backend and error type |
| `backend_health` | Readiness; no URL labels |
| `admission_rejections_total` | By reason: queue_full, rate_limit, deadline, no_worker |
| `scheduler_decision_duration_seconds` | Cost of choosing a worker |
| `client_disconnects_total` | Early disconnects |
| CPU and memory | Standard process metrics |

### 11.2 Exact definitions (changed)

- **TTFT** (time to first token): from when the client sends the request until the first output token of any kind. Queue time is included.
- **Thinking tokens:** `qwen3.5:4b` can "think" before it answers. TTFT counts thinking tokens. **Time to first answer token** does not. Report both, and keep the thinking setting the same in compared runs.
- **ITL** (inter-token latency): time between output tokens, not including TTFT.
- **Total time:** includes the last token.
- Request rate and token rate are different things.
- Different tools may define these differently. Check before comparing numbers.

### 11.3 Benchmark layers (changed)

| Layer | Setup | What it shows |
|---|---|---|
| A. Scheduler micro-test | Fake requests and workers | Policy CPU cost and locking |
| B. Gateway cost | Simple echo backend | HTTP, streaming and routing cost. **Not for comparing policies** |
| **C. Policy simulation** | **Simulator, several workers** | Which policy works better, without a GPU |
| D. One real worker | Ollama on CPU | Real end-to-end behaviour |
| E. Mixed workload | Different sizes, sessions, bursts | Realistic trade-offs |
| F. Failure and long run | Restarts, slow workers, steady load | Recovery and leaks |
| G. Scale simulation | Very many virtual clients | Connection capacity only, not AI capacity |

**What the simulator must do:**

- Have a limited number of active slots and its own waiting line when full.
- Take longer to first token for longer prompts.
- Produce tokens more slowly when more requests are active.
- Allow different speeds per worker.
- Add random variation that can be repeated with a seed.
- Simulate timeouts, resets and crashes.

[llm-d-inference-sim](https://github.com/llm-d/llm-d-inference-sim) may work. Check that it meets this list before using it; if not, build a small one. Set the simulator's speeds from real Ollama measurements on CPU, and check it against one Ollama worker. **Simulator results must always be labelled as simulated.**

### 11.4 Workload profiles

- **Smoke:** one client, short prompt and answer.
- **Steady:** fixed request rate and fixed size distribution.
- **Ramp:** more load in steps until a limit is crossed.
- **Burst:** sudden traffic, then quiet.
- **Mixed sizes:** short, medium and long prompts with different output limits. **This is the main profile for 1.2.** Write down the exact sizes and shares before the first comparison.
- **Sessions:** several turns, repeated system text, optional tool pauses. Only call it an agent benchmark if this is really included.
- **Slow client:** check memory stays limited.
- **Failures:** timeout, reset, bad response, restart, all workers down.
- **Long run:** find leaks and unstable queues.

### 11.5 Fair comparison rules (changed)

- Same model version, quantization, settings, hardware, prompts, output limits, seed and offered load.
- Same `max_in_flight` for every policy.
- Warm up first and report it separately.
- Run at least 5 times and show variation.
- For overload tests, use a **fixed request rate** (open loop). If clients wait for answers (closed loop), overload stays hidden.
- **Prompt caching:** Ollama may reuse earlier prompt text, which changes timing. Record it, and treat all compared runs the same way. The simulator does not model caching.
- Check the load generator itself. If it is overloaded, the run is invalid.
- Report failures and rejections. Never show times for successful requests without the failure rate.
- Keep fake, simulated and real results separate.
- Do not compare different hardware or models as if only the policy changed.
- Publish raw data and exact commands for every headline number.

### 11.6 Comparison runs (changed)

| Run | Policy | Backend | Purpose |
|---|---|---|---|
| B0-direct | No gateway | 1 backend | Reference |
| B0-gateway | Any | **The same 1 backend** | Gateway cost (compare with B0-direct) |
| B1 | Round robin | N workers, same rate | Simple baseline |
| B2 | Least in-flight | N workers, same rate | Main baseline |
| B3 | Workload-aware | N workers, same rate | New policy |
| B4 | Each | Echo backend, high rate | Gateway and scheduler cost |
| B5 | Each | N workers, bursts and failures | Reliability |

Run B1 to B3 **on the simulator only**. Several real workers would share one CPU, so a real comparison would not be fair.

### 11.7 Report template

Experiment ID; date and machine; CPU, RAM, network; OS, Rust version, gateway commit; backend and version; model, quantization, context and settings; thinking on or off; prompt caching setting; policy, version and settings; `max_in_flight`; size distributions; open or closed loop; rate, concurrency, duration, warm-up; successful, rejected, failed, timed out; request rate; output tokens per second; TTFT, first answer token, ITL, total time and queue wait (p50, p95, p99); CPU and RAM use; cost assumptions if any; raw result file; limits and meaning.

---

## 12. Testing and acceptance

### 12.1 Test levels

| Level | Covers | Required |
|---|---|---|
| Unit | Validation, configuration, score, eligibility, timeouts, states, errors | Before merge |
| Invariant | No negative counts, slots freed once, one final state, queue never over limit | Before merge for core rules |
| Async integration | Gateway with fake backend: streaming, cancellation, timeouts, bad answers | Before merge |
| Backend integration | Ollama smoke test | Fake backend required; real test documented |
| Load | Queue limit, overload, scheduler cost, memory and file handles | Release candidates |
| Failure | Worker down or slow, disconnect, shutdown, no workers | Release candidates |
| Security | Authentication, large bodies, bad configuration, hidden headers, admin access | Before public use |
| Compatibility | OpenAI-style normal and streaming behaviour | Before merge |
| Documentation | Quickstart, configuration, benchmark commands, limits | Before merge |

### 12.2 Release checks

- A clean copy builds and tests with documented commands.
- All unit and integration tests pass in CI.
- Formatting, lint and dependency checks pass.
- No secrets needed for local tests and none in the repository.
- The Ollama smoke test passes when Ollama is available, and is skipped cleanly when not.
- Normal and streaming requests work, including disconnects.
- Queue, body size, concurrency and timeout limits are tested.
- All three policies make the expected choice in fixed test cases.
- A benchmark runs from one documented command and writes complete results.
- The results are judged with the rules in 1.4.
- No claim of million-user capacity without data for that exact claim.

### 12.3 CI

CI runs formatting, lint, unit tests, integration tests with fake backends, link checks where practical, dependency audit and a small fixed benchmark. CI must not fail only because Ollama is missing.

---

## 13. Build plan (changed)

| Phase | Work | Done when |
|---|---|---|
| 0. Audit | Check tools, licences, APIs, crates, other projects. Write decisions | Scope and question are agreed |
| 1. Base and fake backend | Define API, envelope, adapter, errors, states. Echo backend. Minimal gateway with health endpoints | A request works with the fake backend; contract tests pass |
| 2. Ollama | OpenAI-compatible adapter, normal requests | A real answer comes from Ollama |
| 3. Streaming | SSE, cancellation, deadlines, request IDs, shutdown | Disconnect and timeout tests pass |
| 4. Workers and queue | Worker registry, health, one queue, slot limits, overload responses | Unhealthy workers are skipped; memory stays limited under overload |
| 5. Baselines and simulator | Round robin, least in-flight, simulator, benchmark runner, raw results | **First baseline report, on the simulator** |
| 6. Workload-aware | Token count, score, decision trace | Judged with 1.4, including where it loses |
| 7. Reliability | Circuit breaker, safe retries, failure and long tests, security review | Release checks pass |
| 8. Public release | README, diagrams, guides, examples, limits, issue templates | Someone else repeats install and benchmark if possible |
| 9. Later | Session affinity, cache-aware routing, priorities, tenants, autoscaling | Only after measurements show a real need |

### 13.1 First steps (no dates)

The two-week day-by-day plan was removed because time depends on the hours available.

1. Install Rust.
2. Start Ollama and check that `qwen3.5:4b` answers.
3. Create a git repository.
4. Do the audit (phase 0), starting with SMG and vLLM Router.
5. Agree on the question in 1.2 and the limits in 1.4.
6. Build phase 1.

---

## 14. Deployment and environments

### 14.1 Developer machine (changed)

Checked on 12 December 2026:

| Item | Result |
|---|---|
| Chip | Apple M1 Pro, 8 cores |
| Memory | 16 GB |
| Free disk | 207 GB |
| Ollama | 0.34.1 installed, **not running** |
| Model | `qwen3.5:4b`, 3.4 GB, Q4_K_M, supports thinking |
| Rust (`rustc`, `cargo`) | **Not found. Must be installed** |
| Docker | 29.9.3 |
| Python | 3.11.9 |

Reuse the existing model. The gateway connects to Ollama's local API, normally `http://localhost:11434`. A small local model proves the request flow, not GPU speed. Measure tokens per second; do not guess.

### 14.2 CPU only (changed)

There is no GPU test. All real runs use the CPU.

On a Mac, Ollama uses the Apple chip's GPU **by default**. To force CPU, make a model copy with the setting `num_gpu 0`. Create a file named `Modelfile`:

```
FROM qwen3.5:4b
PARAMETER num_gpu 0
```

Then run `ollama create qwen-cpu:4b -f Modelfile` and use the model `qwen-cpu:4b`. While it is running, check with `ollama ps` that it says `100% CPU`.

A CPU is much slower than a GPU. Measure the speed first, and use short prompts and answers if needed.

### 14.3 Containers

Containerize the gateway after it works locally: health checks, non-root if possible, resource limits, clean shutdown, no built-in passwords. Kubernetes is later.

### 14.4 Configuration

- Typed, checked configuration with a documented example.
- Safe local defaults, separate from production settings.
- Never log secrets.
- Explicit timeouts and limits; nothing unlimited.
- Configurable addresses, model names, worker limits, policy and policy settings.
- Save a cleaned configuration copy with every benchmark.

---

## 15. Performance and the "million users" rule

### 15.1 Words about load

| Term | Meaning |
|---|---|
| Registered users | Accounts that exist; not capacity |
| Virtual users | Load-generator actors; often idle |
| Concurrent HTTP requests | Requests now in the gateway |
| Concurrent generations | Requests now using the model |
| Offered request rate | Requests per second the load tool tries to send |
| Accepted request rate | Requests per second admitted |
| Completed throughput | Successful requests per second |
| Output-token throughput | Generated tokens per second, all workers |
| SLO capacity | Highest load where time and error targets are still met |

### 15.2 A million users is not a million generations

A million simulated clients can be connected while most do nothing. A million active generations need enough model capacity for all of them. The correct target is a **measured capacity**: model, hardware, sizes, load, concurrency, time target and error budget.

### 15.3 Capacity planning

Little's Law (L = λW) says that the number of requests in the system equals arrival rate times average time. It helps estimate active requests but not token speed, which also depends on prompt and answer length, batching, context, memory, quantization, hardware and settings.

Do not promise a token speed until it is measured. Speed for one request and total speed are different.

### 15.4 Public claims

- Never say "supports one million users" without saying which kind.
- Show the environment and workload next to every chart.
- Report p95 and p99 and errors, not only averages.
- Publish failed experiments and bottlenecks when they matter.
- Compare with a baseline on the same hardware and workload.
- Say whether results are from a fake backend, simulator or Ollama. Say that real runs used CPU only.

---

## 16. GitHub quality and release

### 16.1 Repository

- README starts with the problem, one diagram, a short quickstart and what is and is not built.
- Show a working terminal example early.
- Give a local path with no GPU or cloud account.
- Include decisions, benchmark method, limits, roadmap and contribution guide.
- Only real benchmark output. No invented charts.
- Issue templates: bug, feature, benchmark reproduction, design discussion.
- Small commits with tests.

### 16.2 Getting noticed

No design guarantees popularity. A clear problem, fast quickstart, honest benchmark evidence, a good write-up and active issue handling matter most.

### 16.3 First public demo

Run the same fixed workload through all three policies. Show offered rate, completed rate, p50, p95 and p99 times, errors, queue wait and resource use. Include short and long prompts. If the new policy loses, explain why.

### 16.4 Licence and model rights

Choose a permissive software licence after checking dependencies. Check the model's own licence. A software licence gives no rights to model weights or training data. Add third-party notices and a licence check.

---

## 17. Instructions for Claude Code or another coding agent

Paste these together with this document. Work step by step. Never try to build the whole system in one unchecked change.

### 17.1 Rules

- Read the whole document first. It is the source of requirements.
- First check the repository, Rust version, OS, tools and existing tests.
- Read current official documentation for Rust, Axum, Tokio, the HTTP client, Ollama and telemetry. Use compatible versions. Never invent APIs or flags.
- Write a short plan and decision records before large changes. If you disagree with this document, explain and ask before changing a core decision.
- Do not force a fixed folder structure in advance. Organize by real needs with clear boundaries.
- After each phase run formatter, linter, unit, integration and smoke tests. Report exact commands and results.
- Never claim a test passed if it did not run. If something is missing, say so and run the best possible alternative.
- Do not download a large model by default. Use `qwen3.5:4b` and offline fake tests.
- Never hard-code or log secrets, commit local environment files, or listen publicly by default.
- Do not add Kafka, Redis, PostgreSQL, Kubernetes, consensus, a dashboard or a machine-learning scheduler without a written need.
- Use limited queues and clear timeouts. No blocking work on async threads.
- Keep cancellation and backpressure correct. Add a test for every lifecycle bug.
- Reject unsupported behaviour instead of silently changing its meaning.
- Do not optimize by guessing: measure, find the bottleneck, change one thing, compare.
- Never invent data or claim capacity from idle simulated clients.
- After each phase report: what changed, design choices, commands, test results, gaps and the next small step.

### 17.2 Build order

Follow the phases in **section 13**, in that order. There is only one build order.

### 17.3 When a change is done

Compiling is not enough. It needs a clear requirement, tests for success and failure, documented configuration, useful telemetry and no unlimited resource use. A performance change needs a before and after measurement.

---

## 18. Risks and decisions

| Risk | Effect | Response |
|---|---|---|
| Project repeats existing tools | Few users, unclear value | Audit first; focus on fair comparison |
| CPU only | Real runs are slow; policy results are simulated | Label them; set the simulator from real CPU measurements; make no GPU claims |
| Simulator is unrealistic | Wrong conclusions | Label results; check against Ollama |
| Output length guesses are wrong | New policy performs badly | Measure guess error; keep simple baselines |
| New policy gives no gain | Question answered "no" | Publish the result |
| Poor internet | Downloads block work | Reuse local model and cached dependencies; offline tests |
| Unlimited queue or buffer | Out of memory | Limit everything |
| Retries during outage | More failures | Few retries with random delay; never after streaming starts |
| Old worker data | Bad routing | Timestamps; treat old data as uncertain |
| Different model APIs | Wrong behaviour | Adapter contract and compatibility tests |
| Misleading marketing | Lost trust | Strict claim rules |
| Prompt leaks | Privacy incident | No content logs, hidden secrets, authentication, tests |

### 18.1 Decisions

| Decision | Status | Reason |
|---|---|---|
| Rust for gateway and scheduler | Accepted | Project goal; still measure speed |
| Axum + Tokio | Proposed | Established stack; check versions |
| Ollama for local tests | Accepted | Already installed with a model |
| CPU only, no GPU | Accepted | This is the hardware we run on |
| No message broker at first | Accepted | Not needed |
| Three policies | Accepted | Gives fair baselines |
| Measure before optimizing | Accepted | Stops unsupported claims |
| Million users is a test target, not a promise | Accepted | Clients are not generations |
| One gateway queue with per-worker limits | **Proposed in 1.1** | Keeps scheduling in the gateway |
| Token-based score | **Proposed in 1.1** | Tests whether size information helps |
| Success rules in 1.4 | **Proposed in 1.1** | Fixed before testing |
| One OpenAI-compatible adapter first | **Proposed in 1.1** | Less code |
| No tenants or priorities in first release | **Proposed in 1.1** | Smaller scope |

### 18.2 Open questions

- Minimum Rust version and dependency versions.
- Exact supported API fields.
- Whether authentication is in the first public release (public use must never be without it).
- Whether AIPerf works well for this project.
- Use llm-d-inference-sim or build a simulator.
- How to count input tokens.
- Exact size mix for the main workload.
- Whether `qwen3.5:4b` is fast enough on CPU, or a smaller model is needed.
- Whether the name "InferMesh" is free and safe to use.

---

## 19. Links

APIs, flags and support lists change. Check them again before coding.

**Added in 1.1** (found by web search on 12 December 2026):

- SMG: https://github.com/smg-project/smg
- vLLM Router: https://vllm.ai/blog/2025-12-13-vllm-router-release
- Moving from GenAI-Perf to AIPerf: https://docs.nvidia.com/aiperf/getting-started/migrating-from-gen-ai-perf
- llm-d-inference-sim: https://github.com/llm-d/llm-d-inference-sim

**From 1.0** (not checked again for 1.1):

- vLLM: https://github.com/vllm-project/vllm
- NVIDIA Dynamo architecture: https://docs.nvidia.com/dynamo/v-0-9-1/design-docs/overall-architecture
- NVIDIA Dynamo router: https://docs.nvidia.com/dynamo/dev/knowledge-base/modular-components/router/router-design
- NVIDIA Dynamo: https://github.com/ai-dynamo/dynamo
- llm-d: https://github.com/llm-d/llm-d
- llm-d architecture: https://github.com/llm-d/llm-d/blob/main/docs/architecture/README.md
- SGLang: https://github.com/sgl-project/sglang
- Axum: https://docs.rs/axum/latest/axum/
- Tokio: https://docs.rs/tokio/latest/tokio/
- OpenTelemetry Rust: https://opentelemetry.io/docs/languages/rust/
- Locust distributed load: https://docs.locust.io/en/stable/running-distributed.html
- Locust request rate: https://docs.locust.io/en/stable/increasing-request-rate.html
- NVIDIA benchmarking concepts: https://developer.nvidia.com/blog/llm-benchmarking-fundamental-concepts/
- Ollama download: https://ollama.com/download
- Ollama API: https://docs.ollama.com/api
- Qwen models (check the exact model page and licence): https://huggingface.co/Qwen

---

## Appendix A. First smoke test

- Rust and dependencies are available.
- Gateway starts with safe local settings and prints no secrets.
- Readiness says not ready until a healthy backend exists.
- Ollama is running with `qwen3.5:4b`.
- Normal request returns valid JSON.
- Streaming request returns several correct events and a final event.
- Bad request gets a clear 4xx error.
- Backend down gives a clear 503 without a crash.
- Disconnect frees the slot.
- Full queue returns 503.
- Metrics endpoint shows the expected values.
- Benchmark saves run ID, environment, policy, workload and raw samples.

## Appendix B. How to write a result

> On [hardware], with [model and version], [backend version], [input and output sizes] and [offered request rate], policy X reached [measured throughput] with [p95/p99 time] and [error and rejection rate]. The test used [number] virtual clients and saw [number] active generations. These results apply only to this environment and workload.

Do not write "InferMesh supports one million users" unless the claim is exactly defined and tested.

## Appendix C. Words

| Word | Meaning |
|---|---|
| Admission control | Deciding to accept or reject work |
| Backpressure | Slowing the sender when the receiver is slow, so memory does not fill up |
| Continuous batching | The model engine combines active requests (the model server may do this) |
| Inference worker | A server process that runs the model |
| ITL / TPOT | Time between tokens / time per output token |
| KV cache | Saved model data that avoids computing earlier text again |
| Open-loop load | Requests arrive at a fixed rate, however slow the answers are |
| Closed-loop load | A client waits for an answer before sending again |
| Outstanding tokens | Work a worker has not finished yet |
| SLO | A target for speed or errors |
| TTFT | Time to first token |
| Virtual user | A simulated client, not the same as an active generation |
