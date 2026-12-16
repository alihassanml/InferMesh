# Changelog

## 0.1.0 (not released)
- OpenAI-compatible chat gateway, with and without streaming.
- Ollama-style backends, health checks, one bounded waiting line.
- Policies: round robin, least in-flight, workload-aware. Simulator and comparison program.
- Retries, circuit breaker, API key, metrics, graceful shutdown.
- Web page (chat, dashboard, speed test) and `/v1/status`.
- `loadtest` program for real model servers, and a script to start with Magnitude.
