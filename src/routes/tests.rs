#![cfg(test)]
//! Integration tests driving the actual Axum router end-to-end (real
//! routing, extraction, and JSON (de)serialization), rather than calling
//! handler functions directly.
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use std::time::Duration;

use super::{router, router_with_timeout};
use crate::anchor::AnchorClient;
use crate::db::repo;
use crate::state::AppState;

async fn test_state(anchor_base_url: impl Into<String>) -> AppState {
    let pool = crate::db::connect("sqlite::memory:").await.unwrap();
    AppState {
        pool,
        anchor: AnchorClient::new(anchor_base_url),
        anchor_auth_token: "test-jwt".to_string(),
    }
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

/// A syntactically valid (checksum-correct) Stellar account address, so
/// route-level address validation doesn't reject these fixtures the way
/// it would reject a placeholder string like "GEMPLOYER".
fn fake_address(byte: u8) -> String {
    stellar_strkey::ed25519::PublicKey([byte; 32]).to_string()
}

#[tokio::test]
async fn cors_headers_are_present_for_a_browser_request() {
    let state = test_state("http://unused.example").await;
    let app = router(state, None);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .header("Origin", "https://app.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert!(response
        .headers()
        .contains_key("access-control-allow-origin"));
}

#[tokio::test]
async fn cors_can_be_pinned_to_a_specific_origin() {
    let state = test_state("http://unused.example").await;
    let app = router(state, Some("https://app.example.com".to_string()));

    let response = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .header("Origin", "https://app.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .unwrap(),
        "https://app.example.com"
    );
}

#[tokio::test]
async fn each_response_carries_a_unique_x_request_id() {
    let state = test_state("http://unused.example").await;
    let app = router(state, None);

    let first = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let second = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    let first_id = first
        .headers()
        .get("x-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let second_id = second
        .headers()
        .get("x-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_ne!(first_id, second_id);
}

#[tokio::test]
async fn openapi_json_lists_every_route() {
    let state = test_state("http://unused.example").await;
    let app = router(state, None);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api-docs/openapi.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    let paths = body["paths"].as_object().unwrap();
    for path in [
        "/healthz",
        "/status",
        "/employers",
        "/employers/{address}",
        "/employees",
        "/employees/{address}",
        "/events",
        "/withdrawals",
        "/withdrawals/{id}",
    ] {
        assert!(paths.contains_key(path), "missing path: {path}");
    }
}

#[tokio::test]
async fn swagger_ui_is_served() {
    let state = test_state("http://unused.example").await;
    let app = router(state, None);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/swagger-ui/")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn healthz_returns_ok() {
    let state = test_state("http://unused.example").await;
    let app = router(state, None);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["status"], "ok");
}

#[tokio::test]
async fn healthz_reports_503_when_the_database_is_unreachable() {
    let state = test_state("http://unused.example").await;
    state.pool.close().await;
    let app = router(state, None);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn list_events_paginates_newest_first_with_total() {
    let state = test_state("http://unused.example").await;
    for i in 1..=3 {
        repo::insert_vault_event(
            &state.pool,
            i,
            "2024-01-01T00:00:00Z",
            "tx",
            "deposit",
            "[]",
            "{}",
        )
        .await
        .unwrap();
    }
    let app = router(state, None);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/events?limit=2&offset=0")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["total"], 3);
    let events = body["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["ledger"], 3); // newest first
}

#[tokio::test]
async fn status_reports_null_cursor_before_any_poll() {
    let state = test_state("http://unused.example").await;
    let app = router(state, None);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["last_indexed_ledger"], Value::Null);
    assert_eq!(body["last_event_indexed_at"], Value::Null);
}

#[tokio::test]
async fn status_reports_the_cursor_once_set() {
    let state = test_state("http://unused.example").await;
    repo::set_cursor(&state.pool, 42).await.unwrap();
    let app = router(state, None);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    let body = body_json(response).await;
    assert_eq!(body["last_indexed_ledger"], 42);
}

#[tokio::test]
async fn get_unknown_employer_is_404_with_an_error_body() {
    let state = test_state("http://unused.example").await;
    let app = router(state, None);
    let unknown = fake_address(99);

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/employers/{unknown}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = body_json(response).await;
    assert!(body["error"].as_str().unwrap().contains(&unknown));
}

#[tokio::test]
async fn malformed_address_is_400_not_404() {
    let state = test_state("http://unused.example").await;
    let app = router(state, None);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/employers/not-a-real-address")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn employer_and_their_employees_round_trip() {
    let state = test_state("http://unused.example").await;
    let employer = fake_address(1);
    let employee = fake_address(2);
    repo::apply_employer_delta(&state.pool, &employer, 1_000, 0)
        .await
        .unwrap();
    repo::upsert_employee(&state.pool, &employee, &employer, 10, 0)
        .await
        .unwrap();
    let app = router(state, None);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/employers/{employer}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["balance"], "1000");

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/employers/{employer}/employees"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body.as_array().unwrap().len(), 1);
    assert_eq!(body[0]["address"], employee);
}

#[tokio::test]
async fn list_employers_paginates_and_reports_total() {
    let state = test_state("http://unused.example").await;
    for i in 1..=3u8 {
        repo::apply_employer_delta(&state.pool, &fake_address(i), 100, 0)
            .await
            .unwrap();
    }
    let app = router(state, None);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/employers?limit=2&offset=0")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["total"], 3);
    assert_eq!(body["employers"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn list_all_employees_excludes_removed_and_reports_total() {
    let state = test_state("http://unused.example").await;
    let employer = fake_address(1);
    repo::apply_employer_delta(&state.pool, &employer, 1_000, 0)
        .await
        .unwrap();
    repo::upsert_employee(&state.pool, &fake_address(2), &employer, 10, 0)
        .await
        .unwrap();
    repo::upsert_employee(&state.pool, &fake_address(3), &employer, 20, 0)
        .await
        .unwrap();
    repo::deactivate_employee(&state.pool, &fake_address(3))
        .await
        .unwrap();
    let app = router(state, None);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/employees")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["total"], 1);
    assert_eq!(body["employees"].as_array().unwrap().len(), 1);
    assert_eq!(body["employees"][0]["address"], fake_address(2));
}

#[tokio::test]
async fn create_withdrawal_calls_the_anchor_and_stores_the_interactive_url() {
    let anchor_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/transactions/withdraw/interactive"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "type": "interactive_customer_info_needed",
            "url": "https://anchor.example/interactive?token=xyz",
            "id": "anchor-tx-1",
        })))
        .mount(&anchor_server)
        .await;

    let state = test_state(anchor_server.uri()).await;
    let app = router(state, None);

    let request_body = json!({
        "employee": fake_address(2),
        "amount": "500",
        "asset_code": "USDC",
    });
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/withdrawals")
                .header("content-type", "application/json")
                .body(Body::from(request_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["status"], "anchor_pending");
    assert_eq!(body["anchor_transaction_id"], "anchor-tx-1");
    assert_eq!(
        body["interactive_url"],
        "https://anchor.example/interactive?token=xyz"
    );
}

#[tokio::test]
async fn create_withdrawal_rejects_a_non_positive_amount() {
    let state = test_state("http://unused.example").await;
    let app = router(state, None);

    let request_body = json!({ "employee": fake_address(2), "amount": "0", "asset_code": "USDC" });
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/withdrawals")
                .header("content-type", "application/json")
                .body(Body::from(request_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn an_oversized_request_body_is_rejected() {
    let state = test_state("http://unused.example").await;
    let app = router(state, None);

    // One byte over super::MAX_REQUEST_BODY_BYTES, padded into an
    // otherwise-valid-shaped JSON body via the asset_code field.
    let oversized_asset_code = "A".repeat(super::MAX_REQUEST_BODY_BYTES + 1);
    let request_body = json!({
        "employee": fake_address(2),
        "amount": "500",
        "asset_code": oversized_asset_code,
    });
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/withdrawals")
                .header("content-type", "application/json")
                .body(Body::from(request_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn create_withdrawal_marks_failed_when_the_anchor_errors() {
    let anchor_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/transactions/withdraw/interactive"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&anchor_server)
        .await;

    let state = test_state(anchor_server.uri()).await;
    let app = router(state, None);

    let request_body =
        json!({ "employee": fake_address(2), "amount": "500", "asset_code": "USDC" });
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/withdrawals")
                .header("content-type", "application/json")
                .body(Body::from(request_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();

    // The HTTP call itself still succeeds - it's the withdrawal that
    // failed, which is reflected in its status, not the response code.
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["status"], "failed");
}

#[tokio::test]
async fn a_request_that_outlasts_the_timeout_gets_an_error_response_not_a_hang() {
    let anchor_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/transactions/withdraw/interactive"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(200))
                .set_body_json(json!({
                    "type": "interactive_customer_info_needed",
                    "url": "https://anchor.example/interactive",
                    "id": "anchor-tx-1",
                })),
        )
        .mount(&anchor_server)
        .await;

    let state = test_state(anchor_server.uri()).await;
    // Far shorter than the anchor's 200ms delay, so the timeout fires first.
    let app = router_with_timeout(state, None, Duration::from_millis(20));

    let request_body =
        json!({ "employee": fake_address(2), "amount": "500", "asset_code": "USDC" });
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/withdrawals")
                .header("content-type", "application/json")
                .body(Body::from(request_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();

    // axum's TimeoutLayer maps an elapsed timeout to 408, not a hang or
    // a 500 that would look like our own handler crashed.
    assert_eq!(response.status(), StatusCode::REQUEST_TIMEOUT);
}
