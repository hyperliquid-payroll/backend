pub mod models;
pub mod repo;

use anyhow::{Context, Result};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;

/// Opens (creating if needed) the sqlite database at `database_url` and
/// runs any pending migrations.
pub async fn connect(database_url: &str) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::from_str(database_url)
        .with_context(|| format!("invalid DATABASE_URL: {database_url}"))?
        .create_if_missing(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await
        .context("failed to connect to sqlite database")?;

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .context("failed to run database migrations")?;

    Ok(pool)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_pool() -> SqlitePool {
        connect("sqlite::memory:").await.unwrap()
    }

    #[tokio::test]
    async fn migrations_run_and_employer_delta_accumulates() {
        let pool = test_pool().await;

        repo::apply_employer_delta(&pool, "GEMPLOYER", 1_000, 0)
            .await
            .unwrap();
        repo::apply_employer_delta(&pool, "GEMPLOYER", -400, 0)
            .await
            .unwrap();

        let employer = repo::get_employer(&pool, "GEMPLOYER")
            .await
            .unwrap()
            .expect("employer row should exist");
        assert_eq!(employer.balance, "600");
    }

    #[tokio::test]
    async fn employee_upsert_then_deactivate() {
        let pool = test_pool().await;
        repo::apply_employer_delta(&pool, "GEMPLOYER", 1_000, 0)
            .await
            .unwrap();

        repo::upsert_employee(&pool, "GEMPLOYEE", "GEMPLOYER", 10, 1_700_000_000)
            .await
            .unwrap();
        let employee = repo::get_employee(&pool, "GEMPLOYEE")
            .await
            .unwrap()
            .unwrap();
        assert!(employee.active);
        assert_eq!(employee.rate_per_second, "10");

        repo::deactivate_employee(&pool, "GEMPLOYEE").await.unwrap();
        let employee = repo::get_employee(&pool, "GEMPLOYEE")
            .await
            .unwrap()
            .unwrap();
        assert!(!employee.active);
    }

    #[tokio::test]
    async fn cursor_round_trips() {
        let pool = test_pool().await;
        assert_eq!(repo::get_cursor(&pool).await.unwrap(), None);

        repo::set_cursor(&pool, 100).await.unwrap();
        repo::set_cursor(&pool, 150).await.unwrap();
        assert_eq!(repo::get_cursor(&pool).await.unwrap(), Some(150));
    }

    #[tokio::test]
    async fn withdrawal_round_trips_through_status_updates() {
        let pool = test_pool().await;
        repo::insert_withdrawal(&pool, "wd-1", "GEMPLOYEE", 500, "requested")
            .await
            .unwrap();

        repo::update_withdrawal_status(
            &pool,
            "wd-1",
            "anchor_pending",
            Some("anchor-tx-1"),
            Some("https://anchor.example/interactive/1"),
        )
        .await
        .unwrap();

        let withdrawal = repo::get_withdrawal(&pool, "wd-1").await.unwrap().unwrap();
        assert_eq!(withdrawal.status, "anchor_pending");
        assert_eq!(
            withdrawal.anchor_transaction_id,
            Some("anchor-tx-1".to_string())
        );

        let for_employee = repo::list_withdrawals_for_employee(&pool, "GEMPLOYEE")
            .await
            .unwrap();
        assert_eq!(for_employee.len(), 1);
    }

    #[tokio::test]
    async fn list_employers_is_ordered_and_paginates() {
        let pool = test_pool().await;
        for address in ["GCHARLIE", "GALICE", "GBOB"] {
            repo::apply_employer_delta(&pool, address, 100, 0)
                .await
                .unwrap();
        }

        assert_eq!(repo::count_employers(&pool).await.unwrap(), 3);

        let page1 = repo::list_employers(&pool, 2, 0).await.unwrap();
        assert_eq!(
            page1.iter().map(|e| e.address.as_str()).collect::<Vec<_>>(),
            vec!["GALICE", "GBOB"]
        );

        let page2 = repo::list_employers(&pool, 2, 2).await.unwrap();
        assert_eq!(
            page2.iter().map(|e| e.address.as_str()).collect::<Vec<_>>(),
            vec!["GCHARLIE"]
        );
    }

    #[tokio::test]
    async fn list_employees_excludes_removed_ones() {
        let pool = test_pool().await;
        repo::apply_employer_delta(&pool, "GEMPLOYER", 1_000, 0)
            .await
            .unwrap();
        repo::upsert_employee(&pool, "GALICE", "GEMPLOYER", 10, 0)
            .await
            .unwrap();
        repo::upsert_employee(&pool, "GBOB", "GEMPLOYER", 20, 0)
            .await
            .unwrap();
        repo::deactivate_employee(&pool, "GBOB").await.unwrap();

        assert_eq!(repo::count_employees(&pool).await.unwrap(), 1);
        let employees = repo::list_employees(&pool, 50, 0).await.unwrap();
        assert_eq!(
            employees
                .iter()
                .map(|e| e.address.as_str())
                .collect::<Vec<_>>(),
            vec!["GALICE"]
        );
    }

    #[tokio::test]
    async fn list_recent_events_is_newest_first_and_paginates() {
        let pool = test_pool().await;
        for i in 1..=3 {
            repo::insert_vault_event(
                &pool,
                i,
                "2024-01-01T00:00:00Z",
                "tx",
                "deposit",
                "[]",
                "{}",
            )
            .await
            .unwrap();
        }

        assert_eq!(repo::count_events(&pool).await.unwrap(), 3);

        let page1 = repo::list_recent_events(&pool, 2, 0).await.unwrap();
        assert_eq!(
            page1.iter().map(|e| e.ledger).collect::<Vec<_>>(),
            vec![3, 2]
        );

        let page2 = repo::list_recent_events(&pool, 2, 2).await.unwrap();
        assert_eq!(page2.iter().map(|e| e.ledger).collect::<Vec<_>>(), vec![1]);
    }
}
