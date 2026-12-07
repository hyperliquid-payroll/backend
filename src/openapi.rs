//! Aggregates every route's `#[utoipa::path]` into one OpenAPI document,
//! served interactively at `/swagger-ui` (see routes/mod.rs).
use utoipa::OpenApi;

use crate::db::models::{Employee, Employer, VaultEvent, Withdrawal, WithdrawalStatus};
use crate::routes::{employees, employers, events, health, status, withdrawals};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "treasury-router",
        description = "Indexes payroll_vault events and brokers SEP-24 withdrawals. See the backend README for architecture and status."
    ),
    paths(
        health::health,
        status::status,
        employers::get_employer,
        employers::list_employers,
        employees::get_employee,
        employees::list_employees_for_employer,
        employees::list_all_employees,
        events::list_events,
        withdrawals::create_withdrawal,
        withdrawals::get_withdrawal,
        withdrawals::list_withdrawals,
    ),
    components(schemas(
        Employer,
        Employee,
        VaultEvent,
        Withdrawal,
        WithdrawalStatus,
        employers::ListEmployersResponse,
        employees::EmployeeView,
        employees::ListAllEmployeesResponse,
        events::ListEventsResponse,
        status::StatusView,
        withdrawals::CreateWithdrawalRequest,
    )),
    tags(
        (name = "health", description = "Liveness"),
        (name = "status", description = "Indexer health"),
        (name = "employers", description = "Indexed employer treasury state"),
        (name = "employees", description = "Indexed employee stream state"),
        (name = "events", description = "Raw indexed event log"),
        (name = "withdrawals", description = "SEP-24 withdrawal hand-off"),
    ),
)]
pub struct ApiDoc;
