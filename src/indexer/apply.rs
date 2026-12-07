//! Applies a decoded DomainEvent to the derived employer/employee tables.
//! Every event also lands in the raw vault_events log regardless of
//! whether it has derived state to update (see run_once in mod.rs).
use anyhow::Result;
use chrono::DateTime;
use sqlx::SqlitePool;

use super::events::DomainEvent;
use crate::db::repo;

/// Parses an RPC `ledgerClosedAt` RFC3339 timestamp into unix seconds,
/// matching what `env.ledger().timestamp()` returns on-chain - so an
/// employee row's last_claim_time here lines up with the contract's own
/// accounting.
fn ledger_timestamp(ledger_closed_at: &str) -> i64 {
    DateTime::parse_from_rfc3339(ledger_closed_at)
        .map(|dt| dt.timestamp())
        .unwrap_or(0)
}

pub async fn apply(pool: &SqlitePool, event: &DomainEvent, ledger_closed_at: &str) -> Result<()> {
    let now = ledger_timestamp(ledger_closed_at);

    match event {
        DomainEvent::EmployerRegistered { employer } => {
            repo::apply_employer_delta(pool, employer, 0, 0).await?;
        }
        DomainEvent::Deposited { employer, amount } => {
            repo::apply_employer_delta(pool, employer, *amount, 0).await?;
        }
        DomainEvent::EmployeeRegistered {
            employer,
            employee,
            rate,
        } => {
            repo::upsert_employee(pool, employee, employer, *rate, now).await?;
        }
        DomainEvent::EmployeeRateUpdated {
            employer,
            employee,
            new_rate,
        } => {
            // The contract settles (pays out) accrued salary before a
            // rate change, so the employer's balance also moved; that's
            // captured by the Claimed event the contract emits in the
            // same call, which this indexer also sees and applies.
            repo::upsert_employee(pool, employee, employer, *new_rate, now).await?;
        }
        DomainEvent::EmployeeRemoved { employee } => {
            repo::deactivate_employee(pool, employee).await?;
        }
        DomainEvent::Claimed {
            employer,
            payout,
            fee,
            ..
        } => {
            // The employer is debited the full gross amount (payout + the
            // protocol's fee cut), matching claim.rs in the contract.
            repo::apply_employer_delta(pool, employer, -(payout + fee), 0).await?;
        }
        DomainEvent::AllocatedToYield {
            employer,
            amount,
            shares_minted,
        } => {
            repo::apply_employer_delta(pool, employer, -amount, *shares_minted).await?;
        }
        DomainEvent::DivestedFromYield {
            employer,
            shares,
            amount,
        } => {
            repo::apply_employer_delta(pool, employer, *amount, -shares).await?;
        }
        // Paused/AdminTransferred/FeeBpsSet/FeesWithdrawn don't update the
        // employer/employee index; they're still captured in the raw
        // vault_events log for audit (see run_once).
        DomainEvent::Paused { .. }
        | DomainEvent::AdminTransferred { .. }
        | DomainEvent::FeeBpsSet { .. }
        | DomainEvent::FeesWithdrawn { .. } => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    async fn test_pool() -> SqlitePool {
        db::connect("sqlite::memory:").await.unwrap()
    }

    #[tokio::test]
    async fn deposit_increases_employer_balance() {
        let pool = test_pool().await;
        apply(
            &pool,
            &DomainEvent::EmployerRegistered {
                employer: "GEMPLOYER".into(),
            },
            "2024-01-01T00:00:00Z",
        )
        .await
        .unwrap();
        apply(
            &pool,
            &DomainEvent::Deposited {
                employer: "GEMPLOYER".into(),
                amount: 500,
            },
            "2024-01-01T00:00:00Z",
        )
        .await
        .unwrap();

        let employer = repo::get_employer(&pool, "GEMPLOYER")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(employer.balance, "500");
    }

    #[tokio::test]
    async fn claim_debits_employer_by_gross_amount() {
        let pool = test_pool().await;
        apply(
            &pool,
            &DomainEvent::Deposited {
                employer: "GEMPLOYER".into(),
                amount: 1_000,
            },
            "2024-01-01T00:00:00Z",
        )
        .await
        .unwrap();
        apply(
            &pool,
            &DomainEvent::Claimed {
                employer: "GEMPLOYER".into(),
                employee: "GEMPLOYEE".into(),
                payout: 95,
                fee: 5,
            },
            "2024-01-01T00:00:00Z",
        )
        .await
        .unwrap();

        let employer = repo::get_employer(&pool, "GEMPLOYER")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(employer.balance, "900");
    }

    #[tokio::test]
    async fn allocate_and_divest_move_balance_into_and_out_of_shares() {
        let pool = test_pool().await;
        apply(
            &pool,
            &DomainEvent::Deposited {
                employer: "GEMPLOYER".into(),
                amount: 1_000,
            },
            "2024-01-01T00:00:00Z",
        )
        .await
        .unwrap();
        apply(
            &pool,
            &DomainEvent::AllocatedToYield {
                employer: "GEMPLOYER".into(),
                amount: 1_000,
                shares_minted: 1_000,
            },
            "2024-01-01T00:00:00Z",
        )
        .await
        .unwrap();

        let employer = repo::get_employer(&pool, "GEMPLOYER")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(employer.balance, "0");
        assert_eq!(employer.yield_shares, "1000");

        apply(
            &pool,
            &DomainEvent::DivestedFromYield {
                employer: "GEMPLOYER".into(),
                shares: 1_000,
                amount: 1_100,
            },
            "2024-01-01T00:00:00Z",
        )
        .await
        .unwrap();

        let employer = repo::get_employer(&pool, "GEMPLOYER")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(employer.balance, "1100");
        assert_eq!(employer.yield_shares, "0");
    }

    #[tokio::test]
    async fn employee_registered_sets_last_claim_time_from_ledger_close() {
        let pool = test_pool().await;
        apply(
            &pool,
            &DomainEvent::EmployerRegistered {
                employer: "GEMPLOYER".into(),
            },
            "2024-01-01T00:00:00Z",
        )
        .await
        .unwrap();
        apply(
            &pool,
            &DomainEvent::EmployeeRegistered {
                employer: "GEMPLOYER".into(),
                employee: "GEMPLOYEE".into(),
                rate: 10,
            },
            "2024-01-01T00:00:00Z",
        )
        .await
        .unwrap();

        let employee = repo::get_employee(&pool, "GEMPLOYEE")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(employee.last_claim_time, 1_704_067_200);
    }

    #[tokio::test]
    async fn employee_removed_deactivates() {
        let pool = test_pool().await;
        apply(
            &pool,
            &DomainEvent::EmployerRegistered {
                employer: "GEMPLOYER".into(),
            },
            "2024-01-01T00:00:00Z",
        )
        .await
        .unwrap();
        apply(
            &pool,
            &DomainEvent::EmployeeRegistered {
                employer: "GEMPLOYER".into(),
                employee: "GEMPLOYEE".into(),
                rate: 10,
            },
            "2024-01-01T00:00:00Z",
        )
        .await
        .unwrap();
        apply(
            &pool,
            &DomainEvent::EmployeeRemoved {
                employee: "GEMPLOYEE".into(),
            },
            "2024-01-01T00:00:00Z",
        )
        .await
        .unwrap();

        let employee = repo::get_employee(&pool, "GEMPLOYEE")
            .await
            .unwrap()
            .unwrap();
        assert!(!employee.active);
    }
}
