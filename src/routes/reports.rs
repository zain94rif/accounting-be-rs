use axum::{
    extract::{Extension, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{app::AppState, auth::AuthUser, error::AppError};

#[derive(Deserialize)]
pub struct ReportQuery {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub account_id: Option<Uuid>,
    pub format: Option<String>,
}

impl ReportQuery {
    fn wants_csv(&self) -> Result<bool, AppError> {
        match self.format.as_deref() {
            None | Some("") | Some("json") => Ok(false),
            Some("csv") => Ok(true),
            _ => Err(AppError::BadRequest(
                "format must be 'json' or 'csv'".into(),
            )),
        }
    }

    fn validate(&self) -> Result<(), AppError> {
        if let (Some(from), Some(to)) = (self.from, self.to) {
            if from > to {
                return Err(AppError::BadRequest("from must be <= to".into()));
            }
        }
        Ok(())
    }
}

fn report_response<T: Serialize>(
    name: &str,
    csv: bool,
    headers: &[&str],
    rows: &[Vec<String>],
    json: T,
) -> Response {
    if !csv {
        return Json(json).into_response();
    }
    let mut body = String::new();
    body.push_str(
        &headers
            .iter()
            .map(|cell| csv_cell(cell))
            .collect::<Vec<_>>()
            .join(","),
    );
    body.push('\n');
    for row in rows {
        body.push_str(
            &row.iter()
                .map(|cell| csv_cell(cell))
                .collect::<Vec<_>>()
                .join(","),
        );
        body.push('\n');
    }
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}.csv\""),
            ),
        ],
        body,
    )
        .into_response()
}

fn csv_cell(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn signed_amount(normal_balance: &str, debit: Decimal, credit: Decimal) -> Decimal {
    if normal_balance == "debit" {
        debit - credit
    } else {
        credit - debit
    }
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

#[derive(Serialize, sqlx::FromRow)]
pub struct GeneralLedgerAccount {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub account_type: String,
    pub normal_balance: String,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct GeneralLedgerLine {
    pub entry_date: NaiveDate,
    pub entry_no: String,
    pub memo: Option<String>,
    pub description: Option<String>,
    pub debit: Decimal,
    pub credit: Decimal,
    pub balance: Decimal,
}

#[derive(Serialize)]
pub struct GeneralLedgerResponse {
    pub account: GeneralLedgerAccount,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub opening_balance: Decimal,
    pub lines: Vec<GeneralLedgerLine>,
    pub closing_balance: Decimal,
    pub total_debit: Decimal,
    pub total_credit: Decimal,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct CashFlowLine {
    pub entry_date: NaiveDate,
    pub entry_no: String,
    pub direction: String,
    pub cash_account_code: String,
    pub cash_account_name: String,
    pub counterpart_code: String,
    pub counterpart_name: String,
    pub counterpart_type: String,
    pub amount: Decimal,
}

#[derive(Serialize)]
pub struct CashFlowResponse {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub lines: Vec<CashFlowLine>,
    pub total_inflow: Decimal,
    pub total_outflow: Decimal,
    pub net_cash_flow: Decimal,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/trial-balance", get(trial_balance))
        .route("/balance-sheet", get(balance_sheet))
        .route("/income-statement", get(income_statement))
        .route("/general-ledger", get(general_ledger))
        .route("/cash-flow", get(cash_flow))
}

async fn trial_balance(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<ReportQuery>,
) -> Result<Response, AppError> {
    q.validate()?;
    let csv = q.wants_csv()?;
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
    let csv_rows = rows
        .iter()
        .map(|r| {
            vec![
                r.code.clone(),
                r.name.clone(),
                r.account_type.clone(),
                r.debit.to_string(),
                r.credit.to_string(),
                r.balance.to_string(),
            ]
        })
        .collect::<Vec<_>>();
    Ok(report_response(
        "trial-balance",
        csv,
        &["code", "name", "account_type", "debit", "credit", "balance"],
        &csv_rows,
        TrialBalanceResponse {
            from: q.from,
            to: q.to,
            rows,
            total_debit,
            total_credit,
        },
    ))
}

async fn balance_sheet(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<ReportQuery>,
) -> Result<Response, AppError> {
    q.validate()?;
    let csv = q.wants_csv()?;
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
    let csv_rows = assets
        .iter()
        .chain(liabilities.iter())
        .chain(equity.iter())
        .map(|r| {
            vec![
                r.account_type.clone(),
                r.code.clone(),
                r.name.clone(),
                r.balance.to_string(),
            ]
        })
        .collect::<Vec<_>>();
    Ok(report_response(
        "balance-sheet",
        csv,
        &["section", "code", "name", "balance"],
        &csv_rows,
        BalanceSheetResponse {
            as_of,
            assets,
            liabilities,
            equity,
            total_assets,
            total_liabilities,
            total_equity,
        },
    ))
}

async fn income_statement(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<ReportQuery>,
) -> Result<Response, AppError> {
    q.validate()?;
    let csv = q.wants_csv()?;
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
    let net_income = total_revenue - total_expense;
    let csv_rows = revenues
        .iter()
        .chain(expenses.iter())
        .map(|r| {
            vec![
                r.account_type.clone(),
                r.code.clone(),
                r.name.clone(),
                r.balance.to_string(),
            ]
        })
        .collect::<Vec<_>>();
    Ok(report_response(
        "income-statement",
        csv,
        &["section", "code", "name", "balance"],
        &csv_rows,
        IncomeStatementResponse {
            from: q.from,
            to: q.to,
            net_income,
            revenues,
            expenses,
            total_revenue,
            total_expense,
        },
    ))
}

async fn general_ledger(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<ReportQuery>,
) -> Result<Response, AppError> {
    q.validate()?;
    let csv = q.wants_csv()?;
    let account_id = q
        .account_id
        .ok_or_else(|| AppError::BadRequest("account_id is required".into()))?;

    let account = sqlx::query_as::<_, GeneralLedgerAccount>(
        r#"
        SELECT id, code, name, account_type, normal_balance
        FROM accounts
        WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL
        "#,
    )
    .bind(account_id)
    .bind(user.company_id)
    .fetch_optional(&st.db)
    .await?
    .ok_or(AppError::NotFound)?;

    let opening_sums = sqlx::query_as::<_, (Decimal, Decimal)>(
        r#"
        SELECT COALESCE(SUM(jl.debit), 0)::numeric, COALESCE(SUM(jl.credit), 0)::numeric
        FROM journal_lines jl
        JOIN journal_entries je
          ON je.id = jl.journal_entry_id
         AND je.company_id = $1 AND je.status = 'posted' AND je.deleted_at IS NULL
        WHERE jl.account_id = $2
          AND ($3::date IS NOT NULL AND je.entry_date < $3)
        "#,
    )
    .bind(user.company_id)
    .bind(account_id)
    .bind(q.from)
    .fetch_one(&st.db)
    .await?;
    let mut running = signed_amount(&account.normal_balance, opening_sums.0, opening_sums.1);
    let opening_balance = running;

    let raw_lines = sqlx::query_as::<
        _,
        (
            NaiveDate,
            String,
            Option<String>,
            Option<String>,
            Decimal,
            Decimal,
        ),
    >(
        r#"
        SELECT je.entry_date, je.entry_no, je.memo, jl.description,
               jl.debit::numeric, jl.credit::numeric
        FROM journal_lines jl
        JOIN journal_entries je
          ON je.id = jl.journal_entry_id
         AND je.company_id = $1 AND je.status = 'posted' AND je.deleted_at IS NULL
        WHERE jl.account_id = $2
          AND ($3::date IS NULL OR je.entry_date >= $3)
          AND ($4::date IS NULL OR je.entry_date <= $4)
        ORDER BY je.entry_date, je.entry_no, jl.id
        "#,
    )
    .bind(user.company_id)
    .bind(account_id)
    .bind(q.from)
    .bind(q.to)
    .fetch_all(&st.db)
    .await?;

    let mut lines = Vec::with_capacity(raw_lines.len());
    let mut total_debit = Decimal::ZERO;
    let mut total_credit = Decimal::ZERO;
    for (entry_date, entry_no, memo, description, debit, credit) in raw_lines {
        running += signed_amount(&account.normal_balance, debit, credit);
        total_debit += debit;
        total_credit += credit;
        lines.push(GeneralLedgerLine {
            entry_date,
            entry_no,
            memo,
            description,
            debit,
            credit,
            balance: running,
        });
    }
    let closing_balance = running;
    let csv_rows = lines
        .iter()
        .map(|l| {
            vec![
                l.entry_date.to_string(),
                l.entry_no.clone(),
                l.description
                    .clone()
                    .or_else(|| l.memo.clone())
                    .unwrap_or_default(),
                l.debit.to_string(),
                l.credit.to_string(),
                l.balance.to_string(),
            ]
        })
        .collect::<Vec<_>>();
    Ok(report_response(
        "general-ledger",
        csv,
        &[
            "date",
            "entry_no",
            "description",
            "debit",
            "credit",
            "balance",
        ],
        &csv_rows,
        GeneralLedgerResponse {
            account,
            from: q.from,
            to: q.to,
            opening_balance,
            lines,
            closing_balance,
            total_debit,
            total_credit,
        },
    ))
}

async fn cash_flow(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<ReportQuery>,
) -> Result<Response, AppError> {
    q.validate()?;
    let csv = q.wants_csv()?;
    let lines = sqlx::query_as::<_, CashFlowLine>(
        r#"
        SELECT
          je.entry_date,
          je.entry_no,
          CASE WHEN je.entry_type = 'cash_in' THEN 'in' ELSE 'out' END::text AS direction,
          ca.code AS cash_account_code,
          ca.name AS cash_account_name,
          pa.code AS counterpart_code,
          pa.name AS counterpart_name,
          pa.account_type AS counterpart_type,
          je.cash_amount::numeric AS amount
        FROM journal_entries je
        JOIN accounts ca ON ca.id = je.cash_account_id
        JOIN accounts pa ON pa.id = je.counterpart_account_id
        WHERE je.company_id = $1
          AND je.status = 'posted'
          AND je.deleted_at IS NULL
          AND je.entry_type IN ('cash_in', 'cash_out')
          AND ($2::date IS NULL OR je.entry_date >= $2)
          AND ($3::date IS NULL OR je.entry_date <= $3)
        ORDER BY je.entry_date, je.entry_no
        "#,
    )
    .bind(user.company_id)
    .bind(q.from)
    .bind(q.to)
    .fetch_all(&st.db)
    .await?;

    let mut total_inflow = Decimal::ZERO;
    let mut total_outflow = Decimal::ZERO;
    for line in &lines {
        if line.direction == "in" {
            total_inflow += line.amount;
        } else {
            total_outflow += line.amount;
        }
    }
    let net_cash_flow = total_inflow - total_outflow;
    let csv_rows = lines
        .iter()
        .map(|l| {
            vec![
                l.entry_date.to_string(),
                l.entry_no.clone(),
                l.direction.clone(),
                l.cash_account_code.clone(),
                l.cash_account_name.clone(),
                l.counterpart_code.clone(),
                l.counterpart_name.clone(),
                l.counterpart_type.clone(),
                l.amount.to_string(),
            ]
        })
        .collect::<Vec<_>>();
    Ok(report_response(
        "cash-flow",
        csv,
        &[
            "date",
            "entry_no",
            "direction",
            "cash_account_code",
            "cash_account_name",
            "counterpart_code",
            "counterpart_name",
            "counterpart_type",
            "amount",
        ],
        &csv_rows,
        CashFlowResponse {
            from: q.from,
            to: q.to,
            lines,
            total_inflow,
            total_outflow,
            net_cash_flow,
        },
    ))
}
