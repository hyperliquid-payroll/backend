//! The indexer's main loop: poll Soroban RPC for new payroll_vault
//! events, decode and apply each one, log it to the raw audit table, and
//! advance the cursor - repeating forever on `poll_interval`.
use std::time::Duration;

use sqlx::SqlitePool;
use tokio::sync::watch;

use super::soroban_rpc::{RawEvent, SorobanRpcClient};
use super::{apply, events, xdr_decode};
use crate::db::repo;

const EVENTS_PER_PAGE: u32 = 100;

/// Polls forever on `poll_interval` until `shutdown` carries `true`, at
/// which point the loop exits promptly instead of being dropped mid-poll
/// when the process shuts down - matching the same graceful-shutdown
/// behavior as the HTTP server.
pub async fn run(
    pool: SqlitePool,
    rpc: SorobanRpcClient,
    contract_id: String,
    poll_interval: Duration,
    mut shutdown: watch::Receiver<bool>,
) {
    while !*shutdown.borrow() {
        match run_once(&pool, &rpc, &contract_id).await {
            Ok(processed) if processed > 0 => {
                tracing::info!(processed, "indexed new vault events");
            }
            Ok(_) => {}
            Err(err) => tracing::error!(error = %err, "indexer poll failed; will retry"),
        }
        tokio::select! {
            _ = tokio::time::sleep(poll_interval) => {}
            _ = shutdown.changed() => {}
        }
    }
    tracing::info!("indexer loop shut down cleanly");
}

/// Runs a single poll cycle. Returns how many events were processed.
/// Pulled out of run() so tests can drive it directly against a mocked
/// RPC server without a sleep loop.
pub async fn run_once(
    pool: &SqlitePool,
    rpc: &SorobanRpcClient,
    contract_id: &str,
) -> anyhow::Result<usize> {
    let start_ledger = match repo::get_cursor(pool).await? {
        Some(last) => (last + 1) as u32,
        None => rpc.get_latest_ledger().await?,
    };

    let result = rpc
        .get_events(contract_id, start_ledger, EVENTS_PER_PAGE)
        .await?;

    for raw in &result.events {
        if let Err(err) = process_event(pool, raw).await {
            // One malformed/unrecognized event shouldn't wedge the whole
            // indexer; log it and keep going. It's still visible in
            // tracing output for investigation.
            tracing::warn!(error = %err, ledger = raw.ledger, tx_hash = %raw.tx_hash, "skipping event");
        }
    }

    if let Some(last) = result.events.last() {
        repo::set_cursor(pool, last.ledger as i64).await?;
    } else if start_ledger > 0 {
        // No new events, but still worth recording we checked up to the
        // chain's latest ledger so the next poll doesn't re-scan it.
        repo::set_cursor(pool, result.latest_ledger as i64).await?;
    }

    Ok(result.events.len())
}

async fn process_event(pool: &SqlitePool, raw: &RawEvent) -> anyhow::Result<()> {
    let decoded = events::decode(raw)?;

    let topics_json: Vec<_> = raw
        .topic
        .iter()
        .map(|t| xdr_decode::decode(t).map(|v| xdr_decode::describe(&v)))
        .collect::<anyhow::Result<_>>()?;
    let value = xdr_decode::decode(&raw.value)?;

    repo::insert_vault_event(
        pool,
        raw.ledger as i64,
        &raw.ledger_closed_at,
        &raw.tx_hash,
        decoded.type_tag(),
        &serde_json::to_string(&topics_json)?,
        &serde_json::to_string(&xdr_decode::describe(&value))?,
    )
    .await?;

    apply::apply(pool, &decoded, &raw.ledger_closed_at).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use serde_json::json;
    use std::str::FromStr;
    use stellar_xdr::curr::{
        AccountId, Int128Parts, Limits, PublicKey, ScAddress, ScSymbol, ScVal, StringM, Uint256,
        WriteXdr,
    };
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn b64(val: ScVal) -> String {
        val.to_xdr_base64(Limits::none()).unwrap()
    }

    fn symbol(s: &str) -> String {
        b64(ScVal::Symbol(ScSymbol(StringM::from_str(s).unwrap())))
    }

    fn address(byte: u8) -> String {
        b64(ScVal::Address(ScAddress::Account(AccountId(
            PublicKey::PublicKeyTypeEd25519(Uint256([byte; 32])),
        ))))
    }

    fn i128_val(v: i128) -> ScVal {
        ScVal::I128(Int128Parts {
            hi: (v >> 64) as i64,
            lo: (v as u128 & u64::MAX as u128) as u64,
        })
    }

    #[tokio::test]
    async fn first_poll_starts_from_latest_ledger_when_no_cursor() {
        let pool = db::connect("sqlite::memory:").await.unwrap();
        let server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/"))
            .and(body_string_contains("getLatestLedger"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0", "id": 1, "result": { "sequence": 1000 },
            })))
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/"))
            .and(body_string_contains("getEvents"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0", "id": 1,
                "result": { "latestLedger": 1000, "events": [] },
            })))
            .mount(&server)
            .await;

        let rpc = SorobanRpcClient::new(server.uri());
        let processed = run_once(&pool, &rpc, "CCONTRACT").await.unwrap();
        assert_eq!(processed, 0);
        assert_eq!(repo::get_cursor(&pool).await.unwrap(), Some(1000));
    }

    #[tokio::test]
    async fn processes_and_applies_an_event_then_advances_cursor() {
        let pool = db::connect("sqlite::memory:").await.unwrap();
        repo::set_cursor(&pool, 49).await.unwrap();
        let server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0", "id": 1,
                "result": {
                    "latestLedger": 50,
                    "events": [{
                        "ledger": 50,
                        "ledgerClosedAt": "2024-01-01T00:00:00Z",
                        "txHash": "deadbeef",
                        "topic": [symbol("deposit"), address(1)],
                        "value": b64(i128_val(1_000)),
                    }],
                },
            })))
            .mount(&server)
            .await;

        let rpc = SorobanRpcClient::new(server.uri());
        let processed = run_once(&pool, &rpc, "CCONTRACT").await.unwrap();
        assert_eq!(processed, 1);
        assert_eq!(repo::get_cursor(&pool).await.unwrap(), Some(50));

        let employer = stellar_strkey::ed25519::PublicKey([1u8; 32]).to_string();
        let row = repo::get_employer(&pool, &employer).await.unwrap().unwrap();
        assert_eq!(row.balance, "1000");

        let logged = repo::list_recent_events(&pool, 10, 0).await.unwrap();
        assert_eq!(logged.len(), 1);
        assert_eq!(logged[0].event_type, "deposit");
    }

    #[tokio::test]
    async fn run_exits_promptly_once_shutdown_is_signaled() {
        let pool = db::connect("sqlite::memory:").await.unwrap();
        let server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0", "id": 1,
                "result": { "sequence": 1000, "latestLedger": 1000, "events": [] },
            })))
            .mount(&server)
            .await;

        let rpc = SorobanRpcClient::new(server.uri());
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

        // A poll_interval far longer than this test's timeout: if shutdown
        // weren't observed, the loop would still be asleep when we check.
        let handle = tokio::spawn(run(
            pool,
            rpc,
            "CCONTRACT".to_string(),
            Duration::from_secs(3600),
            shutdown_rx,
        ));

        // Give the loop one chance to complete its first poll and reach
        // the sleep/shutdown select.
        tokio::time::sleep(Duration::from_millis(50)).await;
        shutdown_tx.send(true).unwrap();

        tokio::time::timeout(Duration::from_secs(1), handle)
            .await
            .expect("indexer loop did not exit promptly after shutdown")
            .unwrap();
    }

    #[tokio::test]
    async fn an_unrecognized_event_is_skipped_without_failing_the_poll() {
        let pool = db::connect("sqlite::memory:").await.unwrap();
        repo::set_cursor(&pool, 49).await.unwrap();
        let server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0", "id": 1,
                "result": {
                    "latestLedger": 50,
                    "events": [{
                        "ledger": 50,
                        "ledgerClosedAt": "2024-01-01T00:00:00Z",
                        "txHash": "deadbeef",
                        "topic": [symbol("made_up_event")],
                        "value": b64(i128_val(1)),
                    }],
                },
            })))
            .mount(&server)
            .await;

        let rpc = SorobanRpcClient::new(server.uri());
        // The poll itself succeeds even though the one event in it didn't decode.
        let processed = run_once(&pool, &rpc, "CCONTRACT").await.unwrap();
        assert_eq!(processed, 1);
        // But the cursor still advances past it, so it isn't retried forever.
        assert_eq!(repo::get_cursor(&pool).await.unwrap(), Some(50));
    }
}
