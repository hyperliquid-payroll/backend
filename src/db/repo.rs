//! Query layer. Uses the runtime query builder (`sqlx::query`/`query_as`),
//! not the `query!` macro, so building this crate never needs a live
//! database connection - only running it does.
use sqlx::SqlitePool;

use super::models::{Employee, Employer, VaultEvent, Withdrawal};

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Applies a deposit/allocation/claim delta to an employer's row,
/// creating it at zero first if this is the first event seen for them.
/// Events carry deltas, not absolute balances, so the index is built by
/// summing them in order - the same pattern any chain indexer uses.
///
/// Note: SQLite's INTEGER arithmetic is 64-bit, while the contract's
/// amounts are i128. This is fine for realistic payroll amounts (even in
/// stroops, far below 2^63) but isn't a general i128 accumulator; a
/// production deployment with amounts near that range would need a
/// decimal/bignum column type instead.
pub async fn apply_employer_delta(
    pool: &SqlitePool,
    address: &str,
    balance_delta: i128,
    yield_shares_delta: i128,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO employers (address, balance, yield_shares, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(address) DO UPDATE SET
            balance = CAST(CAST(balance AS INTEGER) + ?2 AS TEXT),
            yield_shares = CAST(CAST(yield_shares AS INTEGER) + ?3 AS TEXT),
            updated_at = ?4",
    )
    .bind(address)
    .bind(balance_delta.to_string())
    .bind(yield_shares_delta.to_string())
    .bind(now())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_employer(pool: &SqlitePool, address: &str) -> sqlx::Result<Option<Employer>> {
    sqlx::query_as::<_, Employer>("SELECT * FROM employers WHERE address = ?1")
        .bind(address)
        .fetch_optional(pool)
        .await
}

/// Paginates through every indexed employer, ordered by address for a
/// stable cursor-free "page N of size M" interface - there's no natural
/// recency ordering (employers aren't indexed in registration order once
/// deltas start applying to existing rows).
pub async fn list_employers(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> sqlx::Result<Vec<Employer>> {
    sqlx::query_as::<_, Employer>("SELECT * FROM employers ORDER BY address LIMIT ?1 OFFSET ?2")
        .bind(limit)
        .bind(offset)
        .fetch_all(pool)
        .await
}

pub async fn count_employers(pool: &SqlitePool) -> sqlx::Result<i64> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM employers")
        .fetch_one(pool)
        .await?;
    Ok(row.0)
}

/// Employee registration/rate-change events carry the full new state, so
/// this is a replace, not a delta.
pub async fn upsert_employee(
    pool: &SqlitePool,
    address: &str,
    employer: &str,
    rate_per_second: i128,
    last_claim_time: i64,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO employees (address, employer, rate_per_second, last_claim_time, active, updated_at)
         VALUES (?1, ?2, ?3, ?4, 1, ?5)
         ON CONFLICT(address) DO UPDATE SET
            rate_per_second = ?3,
            last_claim_time = ?4,
            active = 1,
            updated_at = ?5",
    )
    .bind(address)
    .bind(employer)
    .bind(rate_per_second.to_string())
    .bind(last_claim_time)
    .bind(now())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn deactivate_employee(pool: &SqlitePool, address: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE employees SET active = 0, updated_at = ?2 WHERE address = ?1")
        .bind(address)
        .bind(now())
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn get_employee(pool: &SqlitePool, address: &str) -> sqlx::Result<Option<Employee>> {
    sqlx::query_as::<_, Employee>("SELECT * FROM employees WHERE address = ?1")
        .bind(address)
        .fetch_optional(pool)
        .await
}

pub async fn list_employees_for_employer(
    pool: &SqlitePool,
    employer: &str,
) -> sqlx::Result<Vec<Employee>> {
    sqlx::query_as::<_, Employee>(
        "SELECT * FROM employees WHERE employer = ?1 AND active = 1 ORDER BY address",
    )
    .bind(employer)
    .fetch_all(pool)
    .await
}

/// Paginates through every active employee across all employers, ordered
/// by address.
pub async fn list_employees(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> sqlx::Result<Vec<Employee>> {
    sqlx::query_as::<_, Employee>(
        "SELECT * FROM employees WHERE active = 1 ORDER BY address LIMIT ?1 OFFSET ?2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

pub async fn count_employees(pool: &SqlitePool) -> sqlx::Result<i64> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM employees WHERE active = 1")
        .fetch_one(pool)
        .await?;
    Ok(row.0)
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_vault_event(
    pool: &SqlitePool,
    ledger: i64,
    ledger_closed_at: &str,
    tx_hash: &str,
    event_type: &str,
    topics_json: &str,
    data_json: &str,
) -> sqlx::Result<i64> {
    let result = sqlx::query(
        "INSERT INTO vault_events (ledger, ledger_closed_at, tx_hash, event_type, topics_json, data_json, indexed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(ledger)
    .bind(ledger_closed_at)
    .bind(tx_hash)
    .bind(event_type)
    .bind(topics_json)
    .bind(data_json)
    .bind(now())
    .execute(pool)
    .await?;
    Ok(result.last_insert_rowid())
}

pub async fn list_recent_events(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> sqlx::Result<Vec<VaultEvent>> {
    sqlx::query_as::<_, VaultEvent>(
        "SELECT * FROM vault_events ORDER BY id DESC LIMIT ?1 OFFSET ?2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

pub async fn count_events(pool: &SqlitePool) -> sqlx::Result<i64> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM vault_events")
        .fetch_one(pool)
        .await?;
    Ok(row.0)
}

pub async fn get_cursor(pool: &SqlitePool) -> sqlx::Result<Option<i64>> {
    let row: Option<(i64,)> = sqlx::query_as("SELECT last_ledger FROM indexer_cursor WHERE id = 1")
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|(l,)| l))
}

pub async fn set_cursor(pool: &SqlitePool, last_ledger: i64) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO indexer_cursor (id, last_ledger) VALUES (1, ?1)
         ON CONFLICT(id) DO UPDATE SET last_ledger = ?1",
    )
    .bind(last_ledger)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn insert_withdrawal(
    pool: &SqlitePool,
    id: &str,
    employee: &str,
    amount: i128,
    status: &str,
) -> sqlx::Result<()> {
    let ts = now();
    sqlx::query(
        "INSERT INTO withdrawals (id, employee, amount, status, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
    )
    .bind(id)
    .bind(employee)
    .bind(amount.to_string())
    .bind(status)
    .bind(ts)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn update_withdrawal_status(
    pool: &SqlitePool,
    id: &str,
    status: &str,
    anchor_transaction_id: Option<&str>,
    interactive_url: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE withdrawals SET status = ?2, anchor_transaction_id = ?3, interactive_url = ?4, updated_at = ?5
         WHERE id = ?1",
    )
    .bind(id)
    .bind(status)
    .bind(anchor_transaction_id)
    .bind(interactive_url)
    .bind(now())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_withdrawal(pool: &SqlitePool, id: &str) -> sqlx::Result<Option<Withdrawal>> {
    sqlx::query_as::<_, Withdrawal>("SELECT * FROM withdrawals WHERE id = ?1")
        .bind(id)
        .fetch_optional(pool)
        .await
}

pub async fn list_withdrawals_for_employee(
    pool: &SqlitePool,
    employee: &str,
) -> sqlx::Result<Vec<Withdrawal>> {
    sqlx::query_as::<_, Withdrawal>(
        "SELECT * FROM withdrawals WHERE employee = ?1 ORDER BY created_at DESC",
    )
    .bind(employee)
    .fetch_all(pool)
    .await
}
