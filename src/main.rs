mod anchor;
mod config;
mod db;
mod error;
mod indexer;
mod openapi;
mod routes;
mod state;
mod validation;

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
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let indexer_handle = tokio::spawn(async move {
        indexer::poll::run(
            indexer_pool,
            rpc,
            vault_contract_id,
            poll_interval,
            shutdown_rx,
        )
        .await;
    });

    let app_state = state::AppState {
        pool: pool.clone(),
        anchor: anchor::AnchorClient::new(cfg.anchor_base_url.clone()),
        anchor_auth_token: cfg.anchor_auth_token.clone(),
    };
    let app: Router = routes::router(app_state, cfg.cors_allowed_origin.clone());

    tracing::info!("treasury-router listening on {}", cfg.bind_addr);
    let listener = tokio::net::TcpListener::bind(&cfg.bind_addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            let _ = shutdown_tx.send(true);
        })
        .await?;

    if let Err(err) = indexer_handle.await {
        tracing::error!(error = %err, "indexer task panicked during shutdown");
    }
    Ok(())
}

/// Resolves on SIGINT (ctrl-c) or SIGTERM (what `docker stop`/most
/// orchestrators send), so in-flight requests get a chance to finish
/// instead of being dropped mid-response.
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install SIGINT handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutdown signal received, draining in-flight requests");
}
