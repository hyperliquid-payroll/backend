use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::db::models::{parse_amount, Employee};
use crate::db::repo;
use crate::error::AppError;
use crate::state::AppState;
use crate::validation::validate_stellar_address;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/employees/:address", get(get_employee))
        .route(
            "/employers/:address/employees",
            get(list_employees_for_employer),
        )
        .route("/employees", get(list_all_employees))
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct EmployeeView {
    #[serde(flatten)]
    employee: Employee,
    /// Streamed since last_claim_time, capped at the employer's current
    /// idle balance - mirrors claim.rs's accrued() in the contract. This
    /// is an index-derived estimate for display; the contract's own
    /// claimable() call is the source of truth at claim time.
    estimated_claimable: String,
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct ListEmployeesQuery {
    #[serde(default)]
    now: Option<i64>,
}

#[utoipa::path(get, path = "/employees/{address}", tag = "employees",
    params(
        ("address" = String, Path, description = "Stellar address"),
        ListEmployeesQuery,
    ),
    responses(
        (status = 200, description = "Stream config + estimated claimable", body = EmployeeView),
        (status = 404, description = "Not indexed"),
        (status = 400, description = "Malformed address"),
    ),
)]
pub(crate) async fn get_employee(
    State(state): State<AppState>,
    Path(address): Path<String>,
    Query(query): Query<ListEmployeesQuery>,
) -> Result<Json<EmployeeView>, AppError> {
    validate_stellar_address(&address)?;
    let employee = repo::get_employee(&state.pool, &address)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("no employee indexed for {address}")))?;
    let employer = repo::get_employer(&state.pool, &employee.employer).await?;
    let view = to_view(
        employee,
        employer.as_ref().map(|e| e.balance.as_str()),
        query.now,
    )?;
    Ok(Json(view))
}

#[utoipa::path(get, path = "/employers/{address}/employees", tag = "employees",
    params(("address" = String, Path, description = "Employer's Stellar address")),
    responses((status = 200, description = "That employer's active streams", body = [EmployeeView])),
)]
pub(crate) async fn list_employees_for_employer(
    State(state): State<AppState>,
    Path(employer_address): Path<String>,
) -> Result<Json<Vec<EmployeeView>>, AppError> {
    validate_stellar_address(&employer_address)?;
    let employer = repo::get_employer(&state.pool, &employer_address).await?;
    let employees = repo::list_employees_for_employer(&state.pool, &employer_address).await?;
    let views = employees
        .into_iter()
        .map(|e| to_view(e, employer.as_ref().map(|e| e.balance.as_str()), None))
        .collect::<Result<_, _>>()?;
    Ok(Json(views))
}

#[derive(Debug, Deserialize, IntoParams)]
pub(crate) struct ListAllEmployeesQuery {
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
}

fn default_limit() -> i64 {
    50
}

const MAX_LIMIT: i64 = 500;

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ListAllEmployeesResponse {
    employees: Vec<EmployeeView>,
    total: i64,
}

/// Lists active employees across every employer, paginated. Looks up
/// each one's employer balance individually (one query per row) rather
/// than a join, since this is an admin/ops visibility endpoint, not a
/// hot path - correctness over a few extra queries at this volume.
#[utoipa::path(get, path = "/employees", tag = "employees",
    params(ListAllEmployeesQuery),
    responses((status = 200, description = "Paginated employee list", body = ListAllEmployeesResponse)),
)]
pub(crate) async fn list_all_employees(
    State(state): State<AppState>,
    Query(query): Query<ListAllEmployeesQuery>,
) -> Result<Json<ListAllEmployeesResponse>, AppError> {
    let limit = query.limit.clamp(1, MAX_LIMIT);
    let offset = query.offset.max(0);
    let employees = repo::list_employees(&state.pool, limit, offset).await?;
    let total = repo::count_employees(&state.pool).await?;

    let mut views = Vec::with_capacity(employees.len());
    for employee in employees {
        let employer = repo::get_employer(&state.pool, &employee.employer).await?;
        views.push(to_view(
            employee,
            employer.as_ref().map(|e| e.balance.as_str()),
            None,
        )?);
    }

    Ok(Json(ListAllEmployeesResponse {
        employees: views,
        total,
    }))
}

fn to_view(
    employee: Employee,
    employer_balance: Option<&str>,
    now: Option<i64>,
) -> Result<EmployeeView, AppError> {
    let rate = parse_amount(&employee.rate_per_second)?;
    let balance = employer_balance.map(parse_amount).transpose()?.unwrap_or(0);
    let now = now.unwrap_or_else(|| chrono::Utc::now().timestamp());

    let elapsed = (now - employee.last_claim_time).max(0) as i128;
    let estimated = (elapsed * rate).min(balance).max(0);

    Ok(EmployeeView {
        employee,
        estimated_claimable: estimated.to_string(),
    })
}
