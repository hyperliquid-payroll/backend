use sqlx::SqlitePool;

use crate::anchor::AnchorClient;

/// Shared across every Axum handler via `State<AppState>`.
#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub anchor: AnchorClient,
    pub anchor_auth_token: String,
}
