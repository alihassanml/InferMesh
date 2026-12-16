# InferMesh

**A workload-aware AI inference gateway and benchmarking lab, written in Rust.**

[![CI](https://github.com/alihassanml/InferMesh/actions/workflows/ci.yml/badge.svg)](https://github.com/alihassanml/InferMesh/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

InferMesh sits between applications and model servers. It queues requests, picks a server,
streams the answer back and records what happened. It speaks an OpenAI-compatible chat API and
works with servers that do the same, such as Ollama and Magnitude.

## Features

- **OpenAI-compatible API** with streaming
- **Bounded waiting line** and per-server slot limits
- **Three routing policies:** round-robin, least in-flight and workload-aware
- **Reliability:** health checks, safe retries, circuit breaker, timeouts, graceful shutdown
- **Observability:** Prometheus metrics and a built-in web page with chat and dashboard
- **Benchmarking:** a routing simulator and a speed test for real model servers

## Architecture

```mermaid
flowchart LR
    clients["Clients<br/>web page, apps, loadtest"] --> api["API<br/>key and input checks"]
    subgraph gateway["InferMesh"]
        api --> line["Waiting line"] --> sched["Scheduler<br/>routing policy"] --> adapter["Server adapter"]
        health["Health checks<br/>circuit breaker"] -.-> sched
        api -.-> metrics["Metrics and status"]
    end
    adapter --> server["Model server<br/>Magnitude, Ollama"] --> hw["GPU or CPU"]
```

See [Architecture](docs/architecture.md) for the request pipeline, sequence and state diagrams.

## Quick start

With [Rust](https://rustup.rs) installed:

```sh
git clone https://github.com/alihassanml/InferMesh.git
cd InferMesh
cargo test
cargo run
```

Then open <http://127.0.0.1:8080>. By default the gateway uses a built-in test model called
`echo`, so no model or GPU is needed. To connect a real model, see
[Getting started](docs/getting-started.md).

## Performance

One NVIDIA RTX Spark N1X laptop, one 4B model, one model server, short answers:

| Measure | Result |
|---|---|
| Median time to first token added by the gateway | 2 ms (1 request at once), 6 ms (4 at once, within run-to-run variation) |
| Failed requests in the comparison test | 0 of 240 |
| Median time to first token with 4 requests at once | 1368 ms with 1 slot, 108 ms with 4 slots |

In **simulation**, the workload-aware policy did **not** beat least in-flight, which remains the
default. Method, full tables and how to repeat the tests: [Benchmarks](docs/benchmarks.md).

## Documentation

| Document | Contents |
|---|---|
| [Getting started](docs/getting-started.md) | Installing, running and connecting a model server |
| [Architecture](docs/architecture.md) | Components, request pipeline, reliability, routing, project layout |
| [API](docs/api.md) | Endpoints, headers and errors |
| [Configuration](docs/configuration.md) | Settings and limits |
| [Benchmarks](docs/benchmarks.md) | Measurements and simulation |
| [Limitations](docs/limitations.md) | What is not supported or not tested |
| [Decisions](docs/decisions.md) | Why it is built this way |
| [Related projects](docs/prior-art.md) | Similar tools |

## Project status

Version 0.1.0, not yet released. All 60 automated tests pass on Windows 11 on Arm. It has not had
an independent security review and is not proven for production use.

## Contributing and security

See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md).

## License

[MIT](LICENSE)
