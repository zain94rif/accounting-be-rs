use axum::{extract::{Extension, Query, State}, routing::get, Json, Router};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{app::AppState, auth::AuthUser, error::AppError};

#[derive(Deserialize)]
pub struct ReportQuery {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct TrialBalanceRow {
    pub account_id: Uuid,
    pub code: String,
    pub name: String,
    pub account_type: String,
    pub normal_balance: String,
    pub debit: Decimal,
    pub credit: Decimal,
    pub balance: Decimal,
}

#[derive(Serialize)]
pub struct TrialBalanceResponse {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub rows: Vec<TrialBalanceRow>,
    pub total_debit: Decimal,
    pub total_credit: Decimal,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct BalanceSheetRow {
    pub account_id: Uuid,
    pub code: String,
    pub name: String,
    pub account_type: String,
    pub balance: Decimal,
}

#[derive(Serialize)]
pub struct BalanceSheetResponse {
    pub as_of: NaiveDate,
    pub assets: Vec<BalanceSheetRow>,
    pub liabilities: Vec<BalanceSheetRow>,
    pub equity: Vec<BalanceSheetRow>,
    pub total_assets: Decimal,
    pub total_liabilities: Decimal,
    pub total_equity: Decimal,
}

#[derive(Serialize)]
pub struct IncomeStatementResponse {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub revenues: Vec<BalanceSheetRow>,
    pub expenses: Vec<BalanceSheetRow>,
    pub total_revenue: Decimal,
    pub total_expense: Decimal,
    pub net_income: Decimal,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/trial-balance", get(trial_balance))
        .route("/balance-sheet", get(balance_sheet))
        .route("/income-statement", get(income_statement))
}

async fn trial_balance(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<ReportQuery>,
) -> Result<Json<TrialBalanceResponse>, AppError> {
    let rows = sqlx::query_as::<_, TrialBalanceRow>(
        r#"
        SELECT
          a.id AS account_id, a.code, a.name, a.account_type, a.normal_balance,
          COALESCE(SUM(jl.debit), 0)::numeric AS debit,
          COALESCE(SUM(jl.credit), 0)::numeric AS credit,
          CASE
            WHEN a.normal_balance = 'debit' THEN COALESCE(SUM(jl.debit),0) - COALESCE(SUM(jl.credit),0)
            ELSE COALESCE(SUM(jl.credit),0) - COALESCE(SUM(jl.debit),0)
          END::numeric AS balance
        FROM accounts a
        LEFT JOIN journal_lines jl ON jl.account_id = a.id
        LEFT JOIN journal_entries je
          ON je.id = jl.journal_entry_id
         AND je.company_id = $1
         AND je.status = 'posted'
         AND je.deleted_at IS NULL
         AND ($2::date IS NULL OR je.entry_date >= $2)
         AND ($3::date IS NULL OR je.entry_date <= $3)
        WHERE a.company_id = $1 AND a.deleted_at IS NULL
        GROUP BY a.id, a.code, a.name, a.account_type, a.normal_balance
        ORDER BY a.code
        "#,
    )
    .bind(user.company_id)
    .bind(q.from)
    .bind(q.to)
    .fetch_all(&st.db)
    .await?;

    let total_debit: Decimal = rows.iter().map(|r| r.debit).sum();
    let total_credit: Decimal = rows.iter().map(|r| r.credit).sum();
    Ok(Json(TrialBalanceResponse { from: q.from, to: q.to, rows, total_debit, total_credit }))
}

async fn balance_sheet(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<ReportQuery>,
) -> Result<Json<BalanceSheetResponse>, AppError> {
    let as_of = q.to.unwrap_or_else(|| chrono::Utc::now().date_naive());
    let rows = sqlx::query_as::<_, BalanceSheetRow>(
        r#"
        SELECT
          a.id AS account_id, a.code, a.name, a.account_type,
          CASE
            WHEN a.normal_balance = 'debit' THEN COALESCE(SUM(jl.debit),0) - COALESCE(SUM(jl.credit),0)
            ELSE COALESCE(SUM(jl.credit),0) - COALESCE(SUM(jl.debit),0)
          END::numeric AS balance
        FROM accounts a
        LEFT JOIN journal_lines jl ON jl.account_id = a.id
        LEFT JOIN journal_entries je
          ON je.id = jl.journal_entry_id
         AND je.company_id = $1 AND je.status = 'posted' AND je.deleted_at IS NULL
         AND je.entry_date <= $2
        WHERE a.company_id = $1 AND a.deleted_at IS NULL
          AND a.account_type IN ('asset','liability','equity')
        GROUP BY a.id, a.code, a.name, a.account_type, a.normal_balance
        ORDER BY a.code
        "#,
    )
    .bind(user.company_id)
    .bind(as_of)
    .fetch_all(&st.db)
    .await?;

    let mut assets = vec![];
    let mut liabilities = vec![];
    let mut equity = vec![];
    for r in rows {
        match r.account_type.as_str() {
            "asset" => assets.push(r),
            "liability" => liabilities.push(r),
            "equity" => equity.push(r),
            _ => {}
        }
    }
    let total_assets: Decimal = assets.iter().map(|r| r.balance).sum();
    let total_liabilities: Decimal = liabilities.iter().map(|r| r.balance).sum();
    let total_equity: Decimal = equity.iter().map(|r| r.balance).sum();
    Ok(Json(BalanceSheetResponse { as_of, assets, liabilities, equity, total_assets, total_liabilities, total_equity }))
}

async fn income_statement(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<ReportQuery>,
) -> Result<Json<IncomeStatementResponse>, AppError> {
    let rows = sqlx::query_as::<_, BalanceSheetRow>(
        r#"
        SELECT
          a.id AS account_id, a.code, a.name, a.account_type,
          CASE
            WHEN a.normal_balance = 'debit' THEN COALESCE(SUM(jl.debit),0) - COALESCE(SUM(jl.credit),0)
            ELSE COALESCE(SUM(jl.credit),0) - COALESCE(SUM(jl.debit),0)
          END::numeric AS balance
        FROM accounts a
        LEFT JOIN journal_lines jl ON jl.account_id = a.id
        LEFT JOIN journal_entries je
          ON je.id = jl.journal_entry_id
         AND je.company_id = $1 AND je.status = 'posted' AND je.deleted_at IS NULL
         AND ($2::date IS NULL OR je.entry_date >= $2)
         AND ($3::date IS NULL OR je.entry_date <= $3)
        WHERE a.company_id = $1 AND a.deleted_at IS NULL
          AND a.account_type IN ('revenue','expense')
        GROUP BY a.id, a.code, a.name, a.account_type, a.normal_balance
        ORDER BY a.code
        "#,
    )
    .bind(user.company_id)
    .bind(q.from)
    .bind(q.to)
    .fetch_all(&st.db)
    .await?;

    let mut revenues = vec![];
    let mut expenses = vec![];
    for r in rows {
        match r.account_type.as_str() {
            "revenue" => revenues.push(r),
            "expense" => expenses.push(r),
            _ => {}
        }
    }
    let total_revenue: Decimal = revenues.iter().map(|r| r.balance).sum();
    let total_expense: Decimal = expenses.iter().map(|r| r.balance).sum();
    Ok(Json(IncomeStatementResponse { from: q.from, to: q.to, net_income: total_revenue - total_expense, revenues, expenses, total_revenue, total_expense }))
}
