use crate::error::AppError;
use serde::Serialize;
use utoipa::ToSchema;

/// i128 doesn't fit JSON's f64-based number type losslessly at scale, and
/// SQLite has no native 128-bit integer, so amounts are stored and
/// transmitted as decimal strings - as Stellar/Soroban tooling does for
/// i128s - and parsed at the boundary where arithmetic is actually needed.
pub fn parse_amount(raw: &str) -> Result<i128, AppError> {
    raw.parse::<i128>()
        .map_err(|_| AppError::Internal(anyhow::anyhow!("invalid stored amount: {raw}")))
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct Employer {
    pub address: String,
    /// Decimal string (see parse_amount's doc comment above).
    pub balance: String,
    pub yield_shares: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct Employee {
    pub address: String,
    pub employer: String,
    /// Decimal string (see parse_amount's doc comment above).
    pub rate_per_second: String,
    pub last_claim_time: i64,
    pub active: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct VaultEvent {
    pub id: i64,
    pub ledger: i64,
    pub ledger_closed_at: String,
    pub tx_hash: String,
    pub event_type: String,
    pub topics_json: String,
    pub data_json: String,
    pub indexed_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WithdrawalStatus {
    Requested,
    AnchorPending,
    AnchorCompleted,
    Failed,
}

impl WithdrawalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            WithdrawalStatus::Requested => "requested",
            WithdrawalStatus::AnchorPending => "anchor_pending",
            WithdrawalStatus::AnchorCompleted => "anchor_completed",
            WithdrawalStatus::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct Withdrawal {
    pub id: String,
    pub employee: String,
    /// Decimal string (see parse_amount's doc comment above).
    pub amount: String,
    pub status: String,
    pub anchor_transaction_id: Option<String>,
    pub interactive_url: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
