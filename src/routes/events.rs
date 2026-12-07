use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;

use crate::db::models::VaultEvent;
use crate::db::repo;
use crate::error::AppError;
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/events", get(list_events))
}

#[derive(Debug, Deserialize)]
struct ListEventsQuery {
    #[serde(default = "default_limit")]
    limit: i64,
}

fn default_limit() -> i64 {
    50
}

const MAX_LIMIT: i64 = 500;

async fn list_events(
    State(state): State<AppState>,
    Query(query): Query<ListEventsQuery>,
) -> Result<Json<Vec<VaultEvent>>, AppError> {
    let limit = query.limit.clamp(1, MAX_LIMIT);
    let events = repo::list_recent_events(&state.pool, limit).await?;
    Ok(Json(events))
}
