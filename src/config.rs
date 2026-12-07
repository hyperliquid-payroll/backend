use anyhow::{Context, Result};

pub struct Config {
    pub bind_addr: String,
    pub database_url: String,
    pub soroban_rpc_url: String,
    /// Reserved for when this service builds/verifies Stellar
    /// transactions directly (e.g. a SEP-10 challenge, once that lands -
    /// see src/anchor/mod.rs). Not read yet.
    #[allow(dead_code)]
    pub network_passphrase: String,
    /// Contract address of the deployed payroll_vault instance to index.
    pub vault_contract_id: String,
    /// How often the indexer polls Soroban RPC for new events.
    pub poll_interval_secs: u64,
    /// Base URL of the SEP-24 anchor withdrawals are brokered through.
    pub anchor_base_url: String,
    /// SEP-10 isn't implemented yet; this JWT must be obtained
    /// out-of-band until it is. See src/anchor/mod.rs.
    pub anchor_auth_token: String,
    /// Exact origin (e.g. https://app.example.com) to allow via CORS.
    /// Unset means "allow any origin" - fine for a public read API with
    /// no cookie-based auth, but worth pinning down in production.
    pub cors_allowed_origin: Option<String>,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        dotenvy::dotenv().ok();
        Ok(Self {
            bind_addr: std::env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into()),
            database_url: std::env::var("DATABASE_URL")
                .unwrap_or_else(|_| "sqlite://treasury-router.db".into()),
            soroban_rpc_url: std::env::var("SOROBAN_RPC_URL")
                .unwrap_or_else(|_| "https://soroban-testnet.stellar.org".into()),
            network_passphrase: std::env::var("STELLAR_NETWORK_PASSPHRASE")
                .unwrap_or_else(|_| "Test SDF Network ; September 2015".into()),
            vault_contract_id: std::env::var("VAULT_CONTRACT_ID")
                .context("VAULT_CONTRACT_ID must be set to the deployed payroll_vault address")?,
            poll_interval_secs: parse_poll_interval_secs(std::env::var("POLL_INTERVAL_SECS").ok()),
            anchor_base_url: std::env::var("ANCHOR_BASE_URL")
                .unwrap_or_else(|_| "https://testanchor.stellar.org".into()),
            anchor_auth_token: std::env::var("ANCHOR_AUTH_TOKEN").unwrap_or_default(),
            cors_allowed_origin: std::env::var("CORS_ALLOWED_ORIGIN").ok(),
        })
    }
}

/// Clamped to at least 1s: POLL_INTERVAL_SECS=0 (or an explicit bad
/// value, though that already falls back to the default) would otherwise
/// let the indexer busy-loop against the RPC endpoint as fast as it can
/// respond, with no pacing between polls at all. Pulled out of from_env
/// so it's testable without mutating process-global env vars.
fn parse_poll_interval_secs(raw: Option<String>) -> u64 {
    raw.and_then(|v| v.parse().ok()).unwrap_or(5).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_five_seconds_when_unset() {
        assert_eq!(parse_poll_interval_secs(None), 5);
    }

    #[test]
    fn falls_back_to_the_default_on_a_malformed_value() {
        assert_eq!(
            parse_poll_interval_secs(Some("not-a-number".to_string())),
            5
        );
    }

    #[test]
    fn clamps_an_explicit_zero_up_to_one() {
        assert_eq!(parse_poll_interval_secs(Some("0".to_string())), 1);
    }

    #[test]
    fn passes_through_a_sane_explicit_value() {
        assert_eq!(parse_poll_interval_secs(Some("30".to_string())), 30);
    }
}
