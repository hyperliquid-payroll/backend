# Changelog

Notable changes to `treasury-router`.

## Unreleased

### Added
- The full indexer pipeline: a hand-rolled Soroban RPC client, XDR
  decoding, domain-event mapping, applying deltas to a SQLite index,
  and cursor-based resumption across restarts.
- Read routes over that index: employers, employees, the raw vault
  event log, indexer status, all paginated with a total count.
- A SEP-24 interactive-withdrawal start/poll flow against a real
  anchor, backed by its own `withdrawals` table and status machine.
- OpenAPI spec generation (`utoipa`) served at `/api-docs/openapi.json`
  plus a Swagger UI at `/swagger-ui/`.
- CORS, a request body size cap, a request timeout, response
  compression, request tracing, and a propagated `x-request-id` on
  every response.
- A real `/healthz` that checks database connectivity rather than
  always returning 200.
- A multi-stage Docker build with a `HEALTHCHECK`.

### Fixed
- The indexer's background poll loop now shuts down gracefully
  alongside the HTTP server on SIGINT/SIGTERM, instead of being
  abruptly dropped mid-poll when the process exits.
- Enabled WAL journal mode and a `busy_timeout` on the sqlite pool;
  the default journal mode fails fast with "database is locked" under
  the indexer and an API write contending for the same file.
- Added an explicit timeout to both outbound HTTP clients (Soroban RPC,
  the anchor) - `reqwest::Client::new()` has none by default, which
  would otherwise let a hung upstream stall a request, or the
  indexer's poll loop, indefinitely.
- `POLL_INTERVAL_SECS=0` is clamped up to 1s rather than honored
  literally, to avoid busy-looping against the RPC endpoint.
- Switched `reqwest`'s TLS backend to `rustls` - the default
  native-TLS backend needs `pkg-config`/`libssl-dev`, which the
  `rust:1-slim` Docker builder image doesn't have.
- Pinned `utoipa-swagger-ui` to its v7 line (and `utoipa` to v4); the
  latest major pulls in axum 0.8 transitively, which conflicts with
  this app's axum 0.7 `Router`.

### Known limitations
- No SEP-10 (Web Authentication) - the anchor JWT is passed in via
  config rather than obtained here.
- No on-chain transaction building/simulation for reconciliation; the
  indexer trusts Soroban RPC's event stream as the source of truth.
