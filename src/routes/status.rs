use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use utoipa::ToSchema;

use crate::db::repo;
use crate::error::AppError;
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/status", get(status))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StatusView {
    /// Last ledger the indexer has fully processed. `None` means it
    /// hasn't completed a single poll cycle yet.
    last_indexed_ledger: Option<i64>,
    /// When the most recent event was written to the raw log, if any -
    /// gives a rough sense of indexing lag independent of the cursor.
    last_event_indexed_at: Option<String>,
}

#[utoipa::path(get, path = "/status", tag = "status", responses(
    (status = 200, description = "Indexer health", body = StatusView),
))]
pub(crate) async fn status(State(state): State<AppState>) -> Result<Json<StatusView>, AppError> {
    let last_indexed_ledger = repo::get_cursor(&state.pool).await?;
    let last_event_indexed_at = repo::list_recent_events(&state.pool, 1, 0)
        .await?
        .into_iter()
        .next()
        .map(|e| e.indexed_at);

    Ok(Json(StatusView {
        last_indexed_ledger,
        last_event_indexed_at,
    }))
}
