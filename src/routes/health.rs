use axum::{routing::get, Json, Router};
use serde_json::{json, Value};

use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/healthz", get(health))
}

#[utoipa::path(get, path = "/healthz", tag = "health", responses(
    (status = 200, description = "Service is up", body = Value),
))]
pub(crate) async fn health() -> Json<Value> {
    Json(json!({ "service": "treasury-router", "status": "ok" }))
}
