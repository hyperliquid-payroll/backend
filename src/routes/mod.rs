pub(crate) mod employees;
pub(crate) mod employers;
pub(crate) mod events;
pub(crate) mod health;
pub(crate) mod status;
#[cfg(test)]
mod tests;
pub(crate) mod withdrawals;

use std::time::Duration;

use axum::Router;
use tower::ServiceBuilder;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

use crate::openapi::ApiDoc;
use crate::state::AppState;

/// No request body here is legitimately large (withdrawal requests are a
/// handful of fields); this just bounds how much a malicious or buggy
/// client can make the server buffer.
const MAX_REQUEST_BODY_BYTES: usize = 64 * 1024;

/// Covers the slowest real dependency a request can hit (the anchor, on
/// withdrawal creation/refresh) plus margin, so one hung upstream call
/// can't tie up a connection indefinitely. Exposed as a default rather
/// than a hardcoded constant so tests can exercise the timeout path
/// itself without waiting out a real 15s request.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// `None` allows any origin - fine for a public read API with no
/// cookie-based auth; `Some(origin)` pins it to exactly that origin.
pub fn router(state: AppState, cors_allowed_origin: Option<String>) -> Router {
    router_with_timeout(state, cors_allowed_origin, DEFAULT_REQUEST_TIMEOUT)
}

pub fn router_with_timeout(
    state: AppState,
    cors_allowed_origin: Option<String>,
    request_timeout: Duration,
) -> Router {
    let cors = match cors_allowed_origin {
        Some(origin) => CorsLayer::new().allow_origin(
            origin
                .parse::<axum::http::HeaderValue>()
                .map(AllowOrigin::exact)
                .unwrap_or(AllowOrigin::any()),
        ),
        None => CorsLayer::permissive(),
    };

    // A single combined layer so these two stay correctly nested
    // (set-before-propagate) regardless of where this is slotted in
    // relative to the other layers below.
    let request_id = ServiceBuilder::new()
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .layer(PropagateRequestIdLayer::x_request_id());

    let swagger = SwaggerUi::new("/swagger-ui").url("/api-docs/openapi.json", ApiDoc::openapi());

    Router::new()
        .merge(health::router())
        .merge(employers::router())
        .merge(employees::router())
        .merge(events::router())
        .merge(status::router())
        .merge(withdrawals::router())
        .merge(Router::<AppState>::from(swagger))
        .with_state(state)
        .layer(RequestBodyLimitLayer::new(MAX_REQUEST_BODY_BYTES))
        .layer(TimeoutLayer::new(request_timeout))
        .layer(TraceLayer::new_for_http())
        .layer(request_id)
        .layer(cors)
        .layer(CompressionLayer::new().gzip(true))
}
