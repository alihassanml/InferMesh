# API

## Endpoints

| Address | What it does | Needs the key |
|---|---|---|
| `POST /v1/chat/completions` | Chat, whole or streaming (`"stream": true`) | yes |
| `GET /v1/models` | Models that can be used | yes |
| `GET /v1/status` | Workers, waiting line and totals, as JSON | yes |
| `GET /metrics` | The same for Prometheus | yes |
| `GET /health/live` | The program is running | no |
| `GET /health/ready` | At least one server is usable | no |
| `GET /` | Web page | no (its data does) |

The key is needed only when `INFERMESH_API_KEY` is set. Send it as
`Authorization: Bearer KEY`. Chat requests accept `model`, `messages`, `stream`,
`max_tokens`, `temperature` and `top_p`. Other fields are refused.

## Example

```sh
curl -N http://127.0.0.1:8080/v1/chat/completions \
  -H 'content-type: application/json' \
  -d '{"model":"echo","stream":true,"messages":[{"role":"user","content":"hello"}]}'
```

## Response headers

| Header | Meaning |
|---|---|
| `x-request-id` | Identifier of the request. A safe one sent by the client is kept. |
| `x-queue-wait-ms` | Time the request spent in the waiting line. |

## Errors

```json
{"error": {"message": "...", "type": "...", "code": "queue_full", "request_id": "..."}}
```

| Status | Code | Meaning |
|---:|---|---|
| 400 | `invalid_request` | The request is wrong, or the model server refused it |
| 401 | `invalid_api_key` | The key is missing or wrong |
| 404 | `model_not_found` | No server offers this model |
| 413 | `payload_too_large` | The body is too large |
| 415 | `unsupported_media_type` | The body is not sent as JSON |
| 502 | `backend_failure` | The model server failed |
| 503 | `no_eligible_worker` | No usable server |
| 503 | `queue_full` | The waiting line is full |
| 503 | `queue_timeout` | The request waited too long |
| 503 | `shutting_down` | The gateway is stopping |
| 504 | `request_timeout` | The request took too long |

In a streaming answer that has already started, the error object arrives inside the stream.
