# Decisions

| Decision | Reason |
|---|---|
| Rust with Axum and Tokio | The goal of the project is a Rust request path |
| One process, in-memory line | Enough to test scheduling |
| One OpenAI-compatible adapter | Model servers share this interface |
| One first-in, first-out line with a limit per worker | Keeps scheduling in the gateway |
| Least in-flight as default | The token-based policy did not win |
| Retry only before the answer starts | No repeated or mixed output |
| Breaker counts request failures, apart from health checks | A server can pass a health check and still fail requests |
| No database, broker or dashboard | Not needed yet |
| Licence | **Open** |
| Project name | **Open**: other projects already use "InferMesh" |
