use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};

use crate::anchor::InteractiveWithdrawRequest;
use crate::db::models::{Withdrawal, WithdrawalStatus};
use crate::db::repo;
use crate::error::AppError;
use crate::state::AppState;
use crate::validation::validate_stellar_address;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/withdrawals", post(create_withdrawal))
        .route("/withdrawals/:id", get(get_withdrawal))
        .route("/employees/:address/withdrawals", get(list_withdrawals))
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct CreateWithdrawalRequest {
    employee: String,
    amount: String,
    asset_code: String,
}

#[utoipa::path(post, path = "/withdrawals", tag = "withdrawals",
    request_body = CreateWithdrawalRequest,
    responses(
        (status = 200, description = "Withdrawal recorded (status reflects whether the anchor call succeeded)", body = Withdrawal),
        (status = 400, description = "Invalid address, amount, or asset_code"),
    ),
)]
pub(crate) async fn create_withdrawal(
    State(state): State<AppState>,
    Json(req): Json<CreateWithdrawalRequest>,
) -> Result<Json<Withdrawal>, AppError> {
    validate_stellar_address(&req.employee)?;
    if req.asset_code.trim().is_empty() {
        return Err(AppError::BadRequest(
            "asset_code must not be empty".to_string(),
        ));
    }
    let amount = req
        .amount
        .parse::<i128>()
        .map_err(|_| AppError::BadRequest(format!("invalid amount: {}", req.amount)))?;
    if amount <= 0 {
        return Err(AppError::BadRequest("amount must be positive".to_string()));
    }

    let id = uuid::Uuid::new_v4().to_string();
    repo::insert_withdrawal(
        &state.pool,
        &id,
        &req.employee,
        amount,
        WithdrawalStatus::Requested.as_str(),
    )
    .await?;

    let anchor_req = InteractiveWithdrawRequest {
        asset_code: &req.asset_code,
        account: &req.employee,
        amount: Some(amount.to_string()),
    };

    match state
        .anchor
        .start_interactive_withdrawal(&anchor_req, &state.anchor_auth_token)
        .await
    {
        Ok(response) => {
            if response.kind != "interactive_customer_info_needed" {
                tracing::warn!(
                    kind = %response.kind,
                    withdrawal_id = %id,
                    "anchor returned an unexpected withdraw/interactive response type"
                );
            }
            repo::update_withdrawal_status(
                &state.pool,
                &id,
                WithdrawalStatus::AnchorPending.as_str(),
                Some(&response.id),
                Some(&response.url),
            )
            .await?;
        }
        Err(err) => {
            tracing::error!(error = %err, withdrawal_id = %id, "anchor withdraw/interactive failed");
            repo::update_withdrawal_status(
                &state.pool,
                &id,
                WithdrawalStatus::Failed.as_str(),
                None,
                None,
            )
            .await?;
        }
    }

    let withdrawal = repo::get_withdrawal(&state.pool, &id)
        .await?
        .ok_or_else(|| {
            AppError::Internal(anyhow::anyhow!("withdrawal {id} vanished after insert"))
        })?;
    Ok(Json(withdrawal))
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct GetWithdrawalQuery {
    #[serde(default)]
    refresh: bool,
}

#[utoipa::path(get, path = "/withdrawals/{id}", tag = "withdrawals",
    params(
        ("id" = String, Path, description = "Withdrawal id"),
        GetWithdrawalQuery,
    ),
    responses(
        (status = 200, description = "Withdrawal status", body = Withdrawal),
        (status = 404, description = "No such withdrawal"),
        (status = 502, description = "refresh=true and the anchor call failed"),
    ),
)]
pub(crate) async fn get_withdrawal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<GetWithdrawalQuery>,
) -> Result<Json<Withdrawal>, AppError> {
    let mut withdrawal = repo::get_withdrawal(&state.pool, &id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("no withdrawal {id}")))?;

    if query.refresh && withdrawal.status == WithdrawalStatus::AnchorPending.as_str() {
        if let Some(anchor_tx_id) = withdrawal.anchor_transaction_id.clone() {
            let tx = state
                .anchor
                .get_transaction(&anchor_tx_id, &state.anchor_auth_token)
                .await
                .map_err(|err| AppError::Upstream(err.to_string()))?;
            let new_status = map_anchor_status(&tx.status);
            repo::update_withdrawal_status(
                &state.pool,
                &id,
                new_status.as_str(),
                Some(&anchor_tx_id),
                withdrawal.interactive_url.as_deref(),
            )
            .await?;
            withdrawal = repo::get_withdrawal(&state.pool, &id)
                .await?
                .ok_or_else(|| AppError::Internal(anyhow::anyhow!("withdrawal {id} vanished")))?;
        }
    }

    Ok(Json(withdrawal))
}

/// Maps SEP-24 transaction status values onto our smaller internal set.
/// SEP-24 defines many more (pending_user_transfer_start,
/// pending_external, etc.) that all mean "still in progress" from this
/// service's perspective.
fn map_anchor_status(sep24_status: &str) -> WithdrawalStatus {
    match sep24_status {
        "completed" => WithdrawalStatus::AnchorCompleted,
        "error" | "expired" | "refunded" => WithdrawalStatus::Failed,
        _ => WithdrawalStatus::AnchorPending,
    }
}

#[utoipa::path(get, path = "/employees/{address}/withdrawals", tag = "withdrawals",
    params(("address" = String, Path, description = "Employee's Stellar address")),
    responses((status = 200, description = "That employee's withdrawal history", body = [Withdrawal])),
)]
pub(crate) async fn list_withdrawals(
    State(state): State<AppState>,
    Path(address): Path<String>,
) -> Result<Json<Vec<Withdrawal>>, AppError> {
    validate_stellar_address(&address)?;
    let withdrawals = repo::list_withdrawals_for_employee(&state.pool, &address).await?;
    Ok(Json(withdrawals))
}
