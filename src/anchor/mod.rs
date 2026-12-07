//! SEP-24 client: starts an interactive withdrawal with a Stellar anchor
//! and polls its status. This is the actual hand-off that turns a
//! claimed on-chain payout into money landing in the worker's local
//! currency via mobile money/bank rails - the piece the README
//! describes and the rest of this service exists to broker.
//!
//! Scope note: this implements the SEP-24 interactive-withdraw calls
//! themselves against the real spec shape, but not SEP-10 ("Web
//! Authentication") - the JWT those calls need is passed in rather than
//! obtained here. See ANCHOR_AUTH_TOKEN in .env.example.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// reqwest's default client has no timeout at all, so a hung or
/// slow-walking anchor would otherwise hold the request open indefinitely.
const ANCHOR_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct AnchorClient {
    http: reqwest::Client,
    base_url: String,
}

#[derive(Debug, Serialize)]
pub struct InteractiveWithdrawRequest<'a> {
    pub asset_code: &'a str,
    /// The Stellar account the anchor will eventually debit once the
    /// employee's claimed funds are forwarded to it.
    pub account: &'a str,
    pub amount: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InteractiveWithdrawResponse {
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    pub id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct AnchorTransaction {
    pub id: String,
    pub status: String,
}

#[derive(Debug, Deserialize)]
struct TransactionEnvelope {
    transaction: AnchorTransaction,
}

impl AnchorClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(ANCHOR_REQUEST_TIMEOUT)
                .build()
                .expect("reqwest client with just a timeout should always build"),
            base_url: base_url.into(),
        }
    }

    pub async fn start_interactive_withdrawal(
        &self,
        req: &InteractiveWithdrawRequest<'_>,
        auth_token: &str,
    ) -> Result<InteractiveWithdrawResponse> {
        let url = format!("{}/transactions/withdraw/interactive", self.base_url);
        let response = self
            .http
            .post(&url)
            .bearer_auth(auth_token)
            .form(req)
            .send()
            .await
            .context("request to anchor withdraw/interactive failed")?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            anyhow::bail!("anchor withdraw/interactive returned {status}: {body}");
        }

        response
            .json()
            .await
            .context("invalid JSON from anchor withdraw/interactive")
    }

    pub async fn get_transaction(&self, id: &str, auth_token: &str) -> Result<AnchorTransaction> {
        let url = format!("{}/transaction", self.base_url);
        let response = self
            .http
            .get(&url)
            .bearer_auth(auth_token)
            .query(&[("id", id)])
            .send()
            .await
            .context("request to anchor /transaction failed")?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            anyhow::bail!("anchor /transaction returned {status}: {body}");
        }

        let envelope: TransactionEnvelope = response
            .json()
            .await
            .context("invalid JSON from anchor /transaction")?;
        Ok(envelope.transaction)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn starts_an_interactive_withdrawal() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/transactions/withdraw/interactive"))
            .and(header("Authorization", "Bearer test-jwt"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "type": "interactive_customer_info_needed",
                "url": "https://anchor.example/interactive?token=abc",
                "id": "anchor-tx-1",
            })))
            .mount(&server)
            .await;

        let client = AnchorClient::new(server.uri());
        let req = InteractiveWithdrawRequest {
            asset_code: "USDC",
            account: "GEMPLOYEE",
            amount: Some("100".to_string()),
        };
        let response = client
            .start_interactive_withdrawal(&req, "test-jwt")
            .await
            .unwrap();
        assert_eq!(response.id, "anchor-tx-1");
        assert_eq!(response.kind, "interactive_customer_info_needed");
    }

    #[tokio::test]
    async fn polls_transaction_status() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/transaction"))
            .and(query_param("id", "anchor-tx-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "transaction": { "id": "anchor-tx-1", "status": "completed" },
            })))
            .mount(&server)
            .await;

        let client = AnchorClient::new(server.uri());
        let tx = client
            .get_transaction("anchor-tx-1", "test-jwt")
            .await
            .unwrap();
        assert_eq!(tx.status, "completed");
    }

    #[tokio::test]
    async fn a_hung_anchor_times_out_instead_of_hanging_forever() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/transaction"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({
                        "transaction": { "id": "anchor-tx-1", "status": "completed" },
                    }))
                    .set_delay(Duration::from_secs(60)),
            )
            .mount(&server)
            .await;

        // A client built with its own short timeout, to keep this test
        // fast rather than waiting out the real 10s production value.
        let client = AnchorClient {
            http: reqwest::Client::builder()
                .timeout(Duration::from_millis(100))
                .build()
                .unwrap(),
            base_url: server.uri(),
        };

        let result = tokio::time::timeout(
            Duration::from_secs(2),
            client.get_transaction("anchor-tx-1", "test-jwt"),
        )
        .await
        .expect("get_transaction should return on its own via reqwest's timeout, not hang until this outer timeout");

        assert!(result.is_err(), "expected a client-side timeout error");
    }

    #[tokio::test]
    async fn non_success_status_becomes_an_error() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/transaction"))
            .respond_with(ResponseTemplate::new(404).set_body_string("not found"))
            .mount(&server)
            .await;

        let client = AnchorClient::new(server.uri());
        let result = client.get_transaction("missing", "test-jwt").await;
        assert!(result.is_err());
    }
}
