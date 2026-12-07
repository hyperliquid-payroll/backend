use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::db::models::VaultEvent;
use crate::db::repo;
use crate::error::AppError;
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/events", get(list_events))
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct ListEventsQuery {
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
}

fn default_limit() -> i64 {
    50
}

const MAX_LIMIT: i64 = 500;

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ListEventsResponse {
    events: Vec<VaultEvent>,
    total: i64,
}

#[utoipa::path(get, path = "/events", tag = "events",
    params(ListEventsQuery),
    responses((status = 200, description = "Raw indexed event log, newest first", body = ListEventsResponse)),
)]
pub(crate) async fn list_events(
    State(state): State<AppState>,
    Query(query): Query<ListEventsQuery>,
) -> Result<Json<ListEventsResponse>, AppError> {
    let limit = query.limit.clamp(1, MAX_LIMIT);
    let offset = query.offset.max(0);
    let events = repo::list_recent_events(&state.pool, limit, offset).await?;
    let total = repo::count_events(&state.pool).await?;
    Ok(Json(ListEventsResponse { events, total }))
}
