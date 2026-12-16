# Security

## What the gateway does
- Listens only on this computer by default, and refuses any other address without an API key.
- Optional API key (`Authorization: Bearer ...`) for `/v1/*` and `/metrics`. Health checks stay open.
- Limits body size, output tokens, queue size, waiting time and request time.
- Sends prompts only to the configured model servers: no proxy, no redirects.
- Does not log prompts or answers.
- Uses no request data in metric labels.

## What it does not do
- No TLS. Put it behind a TLS proxy before any network use.
- One shared key; no users, tenants or per-client rate limits.
- No limit on open connections.
- The API key is read from an environment variable and kept in memory as plain text.

This has had no independent security review.

## Reporting a problem
Do not open a public issue with details. Use **Report a vulnerability** on the repository's
Security tab, or contact the maintainer privately.
