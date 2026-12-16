# Configuration

## Environment variables

All settings are environment variables.

| Variable | Default |
|---|---|
| `INFERMESH_BIND` | `127.0.0.1:8080` |
| `INFERMESH_BACKEND` | `echo`, or `ollama` for any OpenAI-compatible server |
| `INFERMESH_BACKEND_URL` | `http://127.0.0.1:11434` (several: separate with commas) |
| `INFERMESH_MODEL` | `qwen-cpu:4b` |
| `INFERMESH_REASONING_EFFORT` | `none` (no thinking) |
| `INFERMESH_MAX_IN_FLIGHT` | `1` for `ollama`, `8` for `echo` (slots per server) |
| `INFERMESH_QUEUE_SIZE` | `100` |
| `INFERMESH_QUEUE_WAIT_SECS` | `10` |
| `INFERMESH_REQUEST_TIMEOUT_SECS` | `300` |
| `INFERMESH_FIRST_TOKEN_TIMEOUT_SECS` | `60` (streaming) |
| `INFERMESH_IDLE_TIMEOUT_SECS` | `30` (streaming) |
| `INFERMESH_SHUTDOWN_DRAIN_SECS` | `30` |
| `INFERMESH_HEALTH_INTERVAL_SECS` | `5` |
| `INFERMESH_MAX_RETRIES` | `1` |
| `INFERMESH_BREAKER_FAILURES` | `3` |
| `INFERMESH_BREAKER_COOLDOWN_SECS` | `30` |
| `INFERMESH_API_KEY` | not set (at least 16 characters) |
| `INFERMESH_MAX_BODY_BYTES` | `1048576` |
| `INFERMESH_DEFAULT_MAX_TOKENS` | `1024` |
| `INFERMESH_MAX_OUTPUT_TOKENS` | `4096` |
| `INFERMESH_POLICY` | `least-in-flight` |
| `INFERMESH_INPUT_WEIGHT` | `0.2` (workload-aware) |
| `INFERMESH_OUTPUT_ESTIMATE` | `average`, or `max-tokens` |
| `INFERMESH_DEFAULT_OUTPUT_TOKENS` | `128` |
| `INFERMESH_START_SPEED` | `20` tokens per second |
| `RUST_LOG` | `info` |

## Protections

| Protection | Default | What the client sees |
|---|---|---|
| Waiting line size | 100 requests | `503 queue_full` |
| Longest wait in line | 10 s | `503 queue_timeout` |
| Longest wait for the first piece (streaming) | 60 s | `504 request_timeout` |
| Longest gap between pieces (streaming) | 30 s | error inside the stream |
| Longest total time | 300 s | `504 request_timeout` |
| Retries, before the answer starts | 1 | nothing, if the retry works |
| Stopping the server | 30 s to finish | new requests get `503 shutting_down` |

The server listens on this computer only. It refuses to listen on the network unless an API
key is set. Prompts and answers are not written to the logs. See [SECURITY.md](../SECURITY.md).
