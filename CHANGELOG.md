# Changelog

## [0.1.0] - Unreleased

### Added
- OpenAI-compatible chat gateway, with and without streaming.
- Adapter for OpenAI-compatible model servers, with health checks.
- Bounded waiting line and per-server slot limits.
- Round-robin, least in-flight and workload-aware routing, with a simulator to compare them.
- Retries, circuit breaker, API key, Prometheus metrics and graceful shutdown.
- Web page with chat, dashboard and speed test, and `/v1/status`.
- `loadtest` program, including a comparison with the model server called directly.
