use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::db::models::Employer;
use crate::db::repo;
use crate::error::AppError;
use crate::state::AppState;
use crate::validation::validate_stellar_address;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/employers/:address", get(get_employer))
        .route("/employers", get(list_employers))
}

#[utoipa::path(get, path = "/employers/{address}", tag = "employers",
    params(("address" = String, Path, description = "Stellar address")),
    responses(
        (status = 200, description = "Indexed employer", body = Employer),
        (status = 404, description = "Not indexed"),
        (status = 400, description = "Malformed address"),
    ),
)]
pub(crate) async fn get_employer(
    State(state): State<AppState>,
    Path(address): Path<String>,
) -> Result<Json<Employer>, AppError> {
    validate_stellar_address(&address)?;
    repo::get_employer(&state.pool, &address)
        .await?
        .map(Json)
        .ok_or_else(|| AppError::NotFound(format!("no employer indexed for {address}")))
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct ListEmployersQuery {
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
pub(crate) struct ListEmployersResponse {
    employers: Vec<Employer>,
    total: i64,
}

#[utoipa::path(get, path = "/employers", tag = "employers",
    params(ListEmployersQuery),
    responses((status = 200, description = "Paginated employer list", body = ListEmployersResponse)),
)]
pub(crate) async fn list_employers(
    State(state): State<AppState>,
    Query(query): Query<ListEmployersQuery>,
) -> Result<Json<ListEmployersResponse>, AppError> {
    let limit = query.limit.clamp(1, MAX_LIMIT);
    let offset = query.offset.max(0);
    let employers = repo::list_employers(&state.pool, limit, offset).await?;
    let total = repo::count_employers(&state.pool).await?;
    Ok(Json(ListEmployersResponse { employers, total }))
}
