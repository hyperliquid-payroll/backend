# Hyper-Liquid Payroll — backend (treasury-router)

Indexes `payroll_vault` events into a local index, and brokers SEP-24
withdrawals through a Stellar anchor so a claimed on-chain payout turns
into money landing in the worker's local currency.

## Overview

`payroll_vault` (see the `contracts` repo) publishes an event for every
state change: deposits, employee registration, claims, yield allocation,
fee/admin actions. This service polls Soroban RPC for those events,
decodes their XDR payloads, and maintains a derived employer/employee
index backed by SQLite - so the frontend can show balances and streaming
state without every client simulating a contract call. It also owns the
withdrawal hand-off: an employee's claim is a Stellar-native transfer;
turning that into, say, NGNC or ARST in a mobile money account is a
SEP-24 interactive withdrawal with an anchor, which this service starts
and tracks.

## Architecture

```
src/
  config.rs     Env-based config (bind addr, db, RPC, anchor, poll interval)
  error.rs      AppError -> consistent JSON error responses
  state.rs      AppState shared across handlers (db pool, anchor client)
  db/
    repo.rs     Query layer (runtime sqlx::query, not the query! macro)
    models.rs   Row types; amounts travel as decimal strings (see below)
  indexer/
    soroban_rpc.rs  Hand-rolled JSON-RPC client (getLatestLedger, getEvents)
    xdr_decode.rs   Decodes base64 XDR ScVals into symbols/addresses/i128s
    events.rs       Maps a raw event onto payroll_vault's actual event set
    apply.rs        Applies a decoded event to the employer/employee index
    poll.rs         The loop: fetch -> decode -> apply -> log -> advance cursor
  anchor/
    mod.rs      SEP-24 client: start an interactive withdrawal, poll status
  validation.rs Stellar address validation at the API boundary
  routes/       employers, employees, events, status, withdrawals, health
```

## Why amounts are strings

Contract amounts are `i128`. SQLite has no 128-bit integer column, and
JSON numbers aren't safe for values at that scale, so amounts are stored
and transmitted as decimal strings end-to-end, parsed only where
arithmetic is actually needed (`db::models::parse_amount`). `apply_employer_delta`'s
SQL still does the actual addition in SQLite's 64-bit `INTEGER`, which is
fine for realistic payroll amounts but isn't a true i128 accumulator -
see the comment on that function.

## API

| Route | What |
|---|---|
| `GET /healthz` | Liveness check. |
| `GET /status` | Indexer health: last indexed ledger, last event's indexed-at time. |
| `GET /employers?limit=&offset=` | Paginated list of every indexed employer, with a total count. |
| `GET /employers/:address` | Indexed treasury balance + yield shares. |
| `GET /employers/:address/employees` | That employer's active streams. |
| `GET /employees?limit=&offset=` | Paginated list of active employees across every employer. |
| `GET /employees/:address` | A stream's config plus an estimated claimable amount. |
| `GET /events?limit=&offset=` | Raw indexed event log, newest first, with a total count. |
| `POST /withdrawals` | `{employee, amount, asset_code}` -> starts a SEP-24 interactive withdrawal. |
| `GET /withdrawals/:id?refresh=true` | Withdrawal status; `refresh` polls the anchor for the latest. |
| `GET /employees/:address/withdrawals` | A worker's withdrawal history. |

Interactive docs (and the raw spec) are generated from the same
`#[utoipa::path]` annotations on each handler, so they can't drift from
the actual routes: `GET /swagger-ui/` (try-it-out UI), `GET /api-docs/openapi.json` (the spec itself).

Every address input is validated as a real Stellar strkey (prefix,
length, checksum) before it reaches a handler. Every error response is
`{"error": "...", "code": "NOT_FOUND" | "BAD_REQUEST" | "UPSTREAM_ERROR" | "INTERNAL_ERROR"}`
- branch on `code`, not the free-text message.

The router also carries CORS (configurable via `CORS_ALLOWED_ORIGIN`,
open by default), a 64KiB request body cap, a 15s request timeout,
request tracing, and a random `x-request-id` on every response (for
correlating a client-reported issue with server logs).

## Getting started

```bash
cp .env.example .env   # set VAULT_CONTRACT_ID to a deployed payroll_vault address
cargo run
```

```bash
cargo test                        # unit + db + HTTP integration tests
cargo clippy --all-targets -- -D warnings
```

### Docker

```bash
docker build -t treasury-router .
docker run --env-file .env -p 8080:8080 treasury-router
```

Multi-stage build; `docker stop` sends SIGTERM, which triggers the
graceful shutdown in `main.rs` - both the HTTP server (in-flight
requests finish draining) and the indexer's poll loop (it finishes its
current cycle and exits, rather than being dropped mid-poll) wait on
the same signal before the process exits.

### Resilience notes

A few things worth knowing if you're operating this service, not just
reading its routes:

- The sqlite pool runs in WAL mode with a 5s `busy_timeout`, so the
  indexer's writes and an API request's writes don't fail outright
  under concurrent access - the default journal mode fails fast with
  "database is locked" under exactly this kind of contention.
- Both outbound HTTP clients (the Soroban RPC client and the anchor
  client) have an explicit request timeout (15s and 10s respectively).
  reqwest has none by default, which would otherwise let a hung
  upstream stall the indexer's poll loop indefinitely - nothing else
  wraps that background loop in a timeout the way `TimeoutLayer` wraps
  HTTP routes.
- `POLL_INTERVAL_SECS=0` is clamped up to 1s rather than honored
  literally, to avoid busy-looping against the RPC endpoint.

## Status

Implemented: the full indexer pipeline (RPC client -> XDR decoding ->
event mapping -> applying to a SQLite index -> cursor-based resumption),
every read route over that index, and the SEP-24 interactive-withdrawal
start/poll flow against the real spec shape.

Not yet implemented: SEP-10 ("Web Authentication") - the JWT the anchor
calls need is passed in via `ANCHOR_AUTH_TOKEN` rather than obtained by
this service (see `src/anchor/mod.rs`). SEP-31 (direct institutional
payouts, as an alternative to SEP-24) isn't implemented either.
