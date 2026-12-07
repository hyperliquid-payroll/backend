mod employees;
mod employers;
mod events;
mod health;
mod status;
#[cfg(test)]
mod tests;
mod withdrawals;

use axum::Router;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::trace::TraceLayer;

use crate::state::AppState;

/// `None` allows any origin - fine for a public read API with no
/// cookie-based auth; `Some(origin)` pins it to exactly that origin.
pub fn router(state: AppState, cors_allowed_origin: Option<String>) -> Router {
    let cors = match cors_allowed_origin {
        Some(origin) => CorsLayer::new().allow_origin(
            origin
                .parse::<axum::http::HeaderValue>()
                .map(AllowOrigin::exact)
                .unwrap_or(AllowOrigin::any()),
        ),
        None => CorsLayer::permissive(),
    };

    Router::new()
        .merge(health::router())
        .merge(employers::router())
        .merge(employees::router())
        .merge(events::router())
        .merge(status::router())
        .merge(withdrawals::router())
        .with_state(state)
        .layer(TraceLayer::new_for_http())
        .layer(cors)
}
