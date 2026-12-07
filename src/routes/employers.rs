use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};

use crate::db::models::Employer;
use crate::db::repo;
use crate::error::AppError;
use crate::state::AppState;
use crate::validation::validate_stellar_address;

pub fn router() -> Router<AppState> {
    Router::new().route("/employers/:address", get(get_employer))
}

async fn get_employer(
    State(state): State<AppState>,
    Path(address): Path<String>,
) -> Result<Json<Employer>, AppError> {
    validate_stellar_address(&address)?;
    repo::get_employer(&state.pool, &address)
        .await?
        .map(Json)
        .ok_or_else(|| AppError::NotFound(format!("no employer indexed for {address}")))
}
