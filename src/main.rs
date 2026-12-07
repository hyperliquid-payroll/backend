mod anchor;
mod config;
mod db;
mod error;
mod indexer;
mod routes;
mod state;

use std::time::Duration;

use axum::Router;

use indexer::soroban_rpc::SorobanRpcClient;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let cfg = config::Config::from_env()?;

    let pool = db::connect(&cfg.database_url).await?;

    let rpc = SorobanRpcClient::new(cfg.soroban_rpc_url.clone());
    let indexer_pool = pool.clone();
    let vault_contract_id = cfg.vault_contract_id.clone();
    let poll_interval = Duration::from_secs(cfg.poll_interval_secs);
    tokio::spawn(async move {
        indexer::poll::run(indexer_pool, rpc, vault_contract_id, poll_interval).await;
    });

    let app_state = state::AppState {
        pool: pool.clone(),
        anchor: anchor::AnchorClient::new(cfg.anchor_base_url.clone()),
        anchor_auth_token: cfg.anchor_auth_token.clone(),
    };
    let app: Router = routes::router(app_state);

    tracing::info!("treasury-router listening on {}", cfg.bind_addr);
    let listener = tokio::net::TcpListener::bind(&cfg.bind_addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
