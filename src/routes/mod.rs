mod employees;
mod employers;
mod events;
mod health;
#[cfg(test)]
mod tests;
mod withdrawals;

use axum::Router;

use crate::state::AppState;

pub fn router(state: AppState) -> Router {
    Router::new()
        .merge(health::router())
        .merge(employers::router())
        .merge(employees::router())
        .merge(events::router())
        .merge(withdrawals::router())
        .with_state(state)
}
