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

use super::router;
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

    let response = app
        .oneshot(
            Request::builder()
                .uri("/employers/GUNKNOWN")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = body_json(response).await;
    assert!(body["error"].as_str().unwrap().contains("GUNKNOWN"));
}

#[tokio::test]
async fn employer_and_their_employees_round_trip() {
    let state = test_state("http://unused.example").await;
    repo::apply_employer_delta(&state.pool, "GEMPLOYER", 1_000, 0)
        .await
        .unwrap();
    repo::upsert_employee(&state.pool, "GEMPLOYEE", "GEMPLOYER", 10, 0)
        .await
        .unwrap();
    let app = router(state, None);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/employers/GEMPLOYER")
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
                .uri("/employers/GEMPLOYER/employees")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body.as_array().unwrap().len(), 1);
    assert_eq!(body[0]["address"], "GEMPLOYEE");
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
        "employee": "GEMPLOYEE",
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

    let request_body = json!({ "employee": "GEMPLOYEE", "amount": "0", "asset_code": "USDC" });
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
async fn create_withdrawal_marks_failed_when_the_anchor_errors() {
    let anchor_server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/transactions/withdraw/interactive"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&anchor_server)
        .await;

    let state = test_state(anchor_server.uri()).await;
    let app = router(state, None);

    let request_body = json!({ "employee": "GEMPLOYEE", "amount": "500", "asset_code": "USDC" });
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
