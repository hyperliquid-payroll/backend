use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Json, Router};
use serde_json::json;

use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/healthz", get(health))
}

/// A real liveness/readiness check: the service is only "ok" if its
/// database is actually reachable, not just if the process is running.
/// A container orchestrator restarting on this (rather than a static
/// "ok") can actually catch a wedged DB connection.
#[utoipa::path(get, path = "/healthz", tag = "health", responses(
    (status = 200, description = "Service and its database are both reachable"),
    (status = 503, description = "Database is unreachable"),
))]
pub(crate) async fn health(State(state): State<AppState>) -> Response {
    match sqlx::query("SELECT 1").execute(&state.pool).await {
        Ok(_) => (
            StatusCode::OK,
            Json(json!({ "service": "treasury-router", "status": "ok" })),
        )
            .into_response(),
        Err(err) => {
            tracing::error!(error = %err, "healthz: database unreachable");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "service": "treasury-router", "status": "database unreachable" })),
            )
                .into_response()
        }
    }
}
