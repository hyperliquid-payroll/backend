//! Minimal JSON-RPC client for the subset of the Soroban RPC spec the
//! indexer needs: getLatestLedger (to find a sane starting point) and
//! getEvents (to actually watch the vault). There's no mature Rust client
//! crate for this; it's a thin, well-specified JSON-RPC surface, so a
//! hand-rolled client is the right amount of dependency.
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

/// Unlike an HTTP route, nothing wraps the indexer's poll loop in a
/// request-level timeout, so without a client-side one a hung RPC node
/// would stall indexing forever rather than erroring out and retrying on
/// the next poll interval.
const RPC_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

pub struct SorobanRpcClient {
    http: reqwest::Client,
    base_url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RawEvent {
    pub ledger: u32,
    #[serde(rename = "ledgerClosedAt")]
    pub ledger_closed_at: String,
    #[serde(rename = "txHash")]
    pub tx_hash: String,
    pub topic: Vec<String>,
    pub value: String,
}

#[derive(Debug, Deserialize)]
pub struct GetEventsResult {
    pub events: Vec<RawEvent>,
    #[serde(rename = "latestLedger")]
    pub latest_ledger: u32,
}

#[derive(Debug, Deserialize)]
struct JsonRpcResponse<T> {
    result: Option<T>,
    error: Option<JsonRpcError>,
}

#[derive(Debug, Deserialize)]
struct JsonRpcError {
    code: i64,
    message: String,
}

#[derive(Debug, Serialize)]
struct JsonRpcRequest<'a> {
    jsonrpc: &'static str,
    id: u32,
    method: &'static str,
    params: &'a Value,
}

impl SorobanRpcClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(RPC_REQUEST_TIMEOUT)
                .build()
                .expect("reqwest client with just a timeout should always build"),
            base_url: base_url.into(),
        }
    }

    async fn call<T: for<'de> Deserialize<'de>>(
        &self,
        method: &'static str,
        params: Value,
    ) -> Result<T> {
        let request = JsonRpcRequest {
            jsonrpc: "2.0",
            id: 1,
            method,
            params: &params,
        };
        let response = self
            .http
            .post(&self.base_url)
            .json(&request)
            .send()
            .await
            .with_context(|| format!("request to Soroban RPC method {method} failed"))?;

        let parsed: JsonRpcResponse<T> = response
            .json()
            .await
            .with_context(|| format!("invalid JSON-RPC response for method {method}"))?;

        if let Some(err) = parsed.error {
            return Err(anyhow!(
                "Soroban RPC error on {method}: {} (code {})",
                err.message,
                err.code
            ));
        }
        parsed.result.ok_or_else(|| {
            anyhow!("Soroban RPC response for {method} had neither result nor error")
        })
    }

    pub async fn get_latest_ledger(&self) -> Result<u32> {
        #[derive(Deserialize)]
        struct Result_ {
            sequence: u32,
        }
        let result: Result_ = self.call("getLatestLedger", json!({})).await?;
        Ok(result.sequence)
    }

    /// Fetches events for `contract_id` starting at `start_ledger`
    /// (inclusive), up to `limit` events.
    pub async fn get_events(
        &self,
        contract_id: &str,
        start_ledger: u32,
        limit: u32,
    ) -> Result<GetEventsResult> {
        let params = json!({
            "startLedger": start_ledger,
            "filters": [{
                "type": "contract",
                "contractIds": [contract_id],
            }],
            "pagination": { "limit": limit },
        });
        self.call("getEvents", params).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn get_latest_ledger_parses_the_sequence() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "result": { "sequence": 12345 },
            })))
            .mount(&server)
            .await;

        let client = SorobanRpcClient::new(server.uri());
        let sequence = client.get_latest_ledger().await.unwrap();
        assert_eq!(sequence, 12345);
    }

    #[tokio::test]
    async fn get_events_parses_events_and_latest_ledger() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "result": {
                    "latestLedger": 500,
                    "events": [{
                        "ledger": 400,
                        "ledgerClosedAt": "2024-01-01T00:00:00Z",
                        "txHash": "deadbeef",
                        "topic": ["AAAADwAAAAdkZXBvc2l0AA=="],
                        "value": "AAAACgAAAAAAAAAAAAAAAAAAAGQ=",
                    }],
                },
            })))
            .mount(&server)
            .await;

        let client = SorobanRpcClient::new(server.uri());
        let result = client.get_events("CCONTRACT", 400, 100).await.unwrap();
        assert_eq!(result.latest_ledger, 500);
        assert_eq!(result.events.len(), 1);
        assert_eq!(result.events[0].ledger, 400);
        assert_eq!(result.events[0].tx_hash, "deadbeef");
    }

    #[tokio::test]
    async fn jsonrpc_error_becomes_an_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "error": { "code": -32600, "message": "invalid request" },
            })))
            .mount(&server)
            .await;

        let client = SorobanRpcClient::new(server.uri());
        let result = client.get_latest_ledger().await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("invalid request"));
    }

    #[tokio::test]
    async fn a_hung_rpc_node_times_out_instead_of_hanging_forever() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(
                        json!({ "jsonrpc": "2.0", "id": 1, "result": { "sequence": 1 } }),
                    )
                    .set_delay(Duration::from_secs(60)),
            )
            .mount(&server)
            .await;

        // A client built with its own short timeout, to keep this test
        // fast rather than waiting out the real 15s production value.
        let client = SorobanRpcClient {
            http: reqwest::Client::builder()
                .timeout(Duration::from_millis(100))
                .build()
                .unwrap(),
            base_url: server.uri(),
        };

        let result = tokio::time::timeout(Duration::from_secs(2), client.get_latest_ledger())
            .await
            .expect("get_latest_ledger should return via reqwest's own timeout, not hang");

        assert!(result.is_err(), "expected a client-side timeout error");
    }
}
