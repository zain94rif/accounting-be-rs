use crate::ui::shared::*;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use sqlx::{FromRow, PgPool};
use topcoat::{
    Result,
    context::{Cx, context},
    router::{page, query_params},
    view::{View, view},
};
use uuid::Uuid;

#[derive(FromRow)]
struct TrialBalanceRowView {
    code: String,
    name: String,
    account_type: String,
    debit: Decimal,
    credit: Decimal,
    balance: Decimal,
}

#[derive(FromRow)]
struct PnlRowView {
    code: String,
    name: String,
    account_type: String,
    balance: Decimal,
}

#[derive(FromRow)]
struct AccountOptionView {
    id: Uuid,
    code: String,
    name: String,
    normal_balance: String,
}

#[derive(FromRow)]
struct GlRawRow {
    entry_date: NaiveDate,
    entry_no: String,
    description: Option<String>,
    memo: Option<String>,
    debit: Decimal,
    credit: Decimal,
}

struct GlLineView {
    entry_date: NaiveDate,
    entry_no: String,
    description: Option<String>,
    memo: Option<String>,
    debit: Decimal,
    credit: Decimal,
    balance: Decimal,
}

#[derive(FromRow)]
struct CashFlowRowView {
    entry_date: NaiveDate,
    entry_no: String,
    direction: String,
    cash_account_code: String,
    counterpart_code: String,
    counterpart_name: String,
    amount: Decimal,
}

#[query_params(error = bad_request)]
struct ReportsQuery {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    account_id: Option<Uuid>,
}

fn csv_query(from: Option<NaiveDate>, to: Option<NaiveDate>, account_id: Option<Uuid>) -> String {
    let mut parts = vec!["format=csv".to_string()];
    if let Some(from) = from {
        parts.push(format!("from={from}"));
    }
    if let Some(to) = to {
        parts.push(format!("to={to}"));
    }
    if let Some(account_id) = account_id {
        parts.push(format!("account_id={account_id}"));
    }
    format!("?{}", parts.join("&"))
}

#[page("/reports")]
pub(crate) async fn reports_page(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let query = query_params::<ReportsQuery>(cx)?;
    let company_id = current_company(cx).await?;
    let invalid_range = matches!((query.from, query.to), (Some(f), Some(t)) if f > t);
    let (from, to) = if invalid_range {
        (None, None)
    } else {
        (query.from, query.to)
    };

    let mut account_options: Vec<AccountOptionView> = Vec::new();
    let mut tb: Vec<TrialBalanceRowView> = Vec::new();
    let mut revenue: Vec<PnlRowView> = Vec::new();
    let mut expense: Vec<PnlRowView> = Vec::new();
    let mut total_assets = Decimal::ZERO;
    let mut total_liabilities = Decimal::ZERO;
    let mut total_equity = Decimal::ZERO;
    let mut gl_lines: Vec<GlLineView> = Vec::new();
    let mut gl_opening = Decimal::ZERO;
    let mut gl_closing = Decimal::ZERO;
    let mut cash_lines: Vec<CashFlowRowView> = Vec::new();
    let mut total_inflow = Decimal::ZERO;
    let mut total_outflow = Decimal::ZERO;

    if let Some(company_id) = company_id {
        account_options = sqlx::query_as::<_, AccountOptionView>(
            r#"
            SELECT id, code, name, normal_balance
            FROM accounts
            WHERE company_id = $1 AND deleted_at IS NULL
            ORDER BY code
            "#,
        )
        .bind(company_id)
        .fetch_all(pool)
        .await?;

        tb = sqlx::query_as::<_, TrialBalanceRowView>(
            r#"
            SELECT a.code, a.name, a.account_type,
              COALESCE(SUM(jl.debit),0)::numeric AS debit,
              COALESCE(SUM(jl.credit),0)::numeric AS credit,
              CASE WHEN a.normal_balance='debit'
                   THEN COALESCE(SUM(jl.debit),0)-COALESCE(SUM(jl.credit),0)
                   ELSE COALESCE(SUM(jl.credit),0)-COALESCE(SUM(jl.debit),0)
              END::numeric AS balance
            FROM accounts a
            LEFT JOIN journal_lines jl ON jl.account_id=a.id
            LEFT JOIN journal_entries je ON je.id=jl.journal_entry_id
              AND je.company_id=$1 AND je.status='posted' AND je.deleted_at IS NULL
              AND ($2::date IS NULL OR je.entry_date >= $2)
              AND ($3::date IS NULL OR je.entry_date <= $3)
            WHERE a.company_id=$1 AND a.deleted_at IS NULL
            GROUP BY a.id,a.code,a.name,a.account_type,a.normal_balance
            ORDER BY a.code
            "#,
        )
        .bind(company_id)
        .bind(from)
        .bind(to)
        .fetch_all(pool)
        .await?;

        let pnl = sqlx::query_as::<_, PnlRowView>(
            r#"
            SELECT a.code, a.name, a.account_type,
              CASE WHEN a.normal_balance='debit'
                   THEN COALESCE(SUM(jl.debit),0)-COALESCE(SUM(jl.credit),0)
                   ELSE COALESCE(SUM(jl.credit),0)-COALESCE(SUM(jl.debit),0)
              END::numeric AS balance
            FROM accounts a
            LEFT JOIN journal_lines jl ON jl.account_id=a.id
            LEFT JOIN journal_entries je ON je.id=jl.journal_entry_id
              AND je.company_id=$1 AND je.status='posted' AND je.deleted_at IS NULL
              AND ($2::date IS NULL OR je.entry_date >= $2)
              AND ($3::date IS NULL OR je.entry_date <= $3)
            WHERE a.company_id=$1 AND a.deleted_at IS NULL AND a.account_type IN ('revenue','expense')
            GROUP BY a.id,a.code,a.name,a.account_type,a.normal_balance
            ORDER BY a.code
            "#,
        )
        .bind(company_id)
        .bind(from)
        .bind(to)
        .fetch_all(pool)
        .await?;
        for r in pnl {
            if r.account_type == "revenue" {
                revenue.push(r);
            } else {
                expense.push(r);
            }
        }

        let as_of = to.unwrap_or_else(|| chrono::Utc::now().date_naive());
        let bs = sqlx::query_as::<_, (String, Decimal)>(
            r#"
            SELECT a.account_type,
              CASE WHEN a.normal_balance='debit'
                   THEN COALESCE(SUM(jl.debit),0)-COALESCE(SUM(jl.credit),0)
                   ELSE COALESCE(SUM(jl.credit),0)-COALESCE(SUM(jl.debit),0)
              END::numeric AS balance
            FROM accounts a
            LEFT JOIN journal_lines jl ON jl.account_id=a.id
            LEFT JOIN journal_entries je ON je.id=jl.journal_entry_id
              AND je.company_id=$1 AND je.status='posted' AND je.deleted_at IS NULL
              AND je.entry_date <= $2
            WHERE a.company_id=$1 AND a.deleted_at IS NULL
              AND a.account_type IN ('asset','liability','equity')
            GROUP BY a.id,a.account_type,a.normal_balance
            "#,
        )
        .bind(company_id)
        .bind(as_of)
        .fetch_all(pool)
        .await?;
        for (kind, balance) in bs {
            match kind.as_str() {
                "asset" => total_assets += balance,
                "liability" => total_liabilities += balance,
                "equity" => total_equity += balance,
                _ => {}
            }
        }

        let selected_account = query
            .account_id
            .filter(|id| account_options.iter().any(|a| a.id == *id))
            .or_else(|| account_options.first().map(|a| a.id));
        if let Some(account_id) = selected_account {
            let normal_balance = account_options
                .iter()
                .find(|a| a.id == account_id)
                .map(|a| a.normal_balance.as_str())
                .unwrap_or("debit");
            let sign = if normal_balance == "debit" {
                Decimal::ONE
            } else {
                Decimal::NEGATIVE_ONE
            };
            let (open_debit, open_credit) = sqlx::query_as::<_, (Decimal, Decimal)>(
                r#"
                SELECT COALESCE(SUM(jl.debit),0)::numeric, COALESCE(SUM(jl.credit),0)::numeric
                FROM journal_lines jl
                JOIN journal_entries je ON je.id=jl.journal_entry_id
                  AND je.company_id=$1 AND je.status='posted' AND je.deleted_at IS NULL
                WHERE jl.account_id=$2 AND ($3::date IS NOT NULL AND je.entry_date < $3)
                "#,
            )
            .bind(company_id)
            .bind(account_id)
            .bind(from)
            .fetch_one(pool)
            .await?;
            gl_opening = (open_debit - open_credit) * sign;
            gl_closing = gl_opening;

            let rows = sqlx::query_as::<_, GlRawRow>(
                r#"
                SELECT je.entry_date, je.entry_no, jl.description, je.memo,
                       jl.debit::numeric, jl.credit::numeric
                FROM journal_lines jl
                JOIN journal_entries je ON je.id=jl.journal_entry_id
                  AND je.company_id=$1 AND je.status='posted' AND je.deleted_at IS NULL
                WHERE jl.account_id=$2
                  AND ($3::date IS NULL OR je.entry_date >= $3)
                  AND ($4::date IS NULL OR je.entry_date <= $4)
                ORDER BY je.entry_date, je.entry_no, jl.id
                "#,
            )
            .bind(company_id)
            .bind(account_id)
            .bind(from)
            .bind(to)
            .fetch_all(pool)
            .await?;
            for r in rows {
                gl_closing += (r.debit - r.credit) * sign;
                gl_lines.push(GlLineView {
                    entry_date: r.entry_date,
                    entry_no: r.entry_no,
                    description: r.description,
                    memo: r.memo,
                    debit: r.debit,
                    credit: r.credit,
                    balance: gl_closing,
                });
            }
        }

        cash_lines = sqlx::query_as::<_, CashFlowRowView>(
            r#"
            SELECT je.entry_date, je.entry_no,
              CASE WHEN je.entry_type='cash_in' THEN 'in' ELSE 'out' END::text AS direction,
              ca.code AS cash_account_code, pa.code AS counterpart_code,
              pa.name AS counterpart_name, je.cash_amount::numeric AS amount
            FROM journal_entries je
            JOIN accounts ca ON ca.id=je.cash_account_id
            JOIN accounts pa ON pa.id=je.counterpart_account_id
            WHERE je.company_id=$1 AND je.status='posted' AND je.deleted_at IS NULL
              AND je.entry_type IN ('cash_in','cash_out')
              AND ($2::date IS NULL OR je.entry_date >= $2)
              AND ($3::date IS NULL OR je.entry_date <= $3)
            ORDER BY je.entry_date, je.entry_no
            "#,
        )
        .bind(company_id)
        .bind(from)
        .bind(to)
        .fetch_all(pool)
        .await?;
        for line in &cash_lines {
            if line.direction == "in" {
                total_inflow += line.amount;
            } else {
                total_outflow += line.amount;
            }
        }
    }

    let total_debit: Decimal = tb.iter().map(|r| r.debit).sum();
    let total_credit: Decimal = tb.iter().map(|r| r.credit).sum();
    let total_revenue: Decimal = revenue.iter().map(|r| r.balance).sum();
    let total_expense: Decimal = expense.iter().map(|r| r.balance).sum();
    let net_income = total_revenue - total_expense;
    let net_cash_flow = total_inflow - total_outflow;
    let csv_common = csv_query(from, to, None);
    let csv_gl = csv_query(from, to, query.account_id);
    Ok(view! {
        <div class="page-heading">
            <div>
                <p class="eyebrow">"Financial reports"</p>
                <h1>"Reports"</h1>
                <p class="subheading">"Trial balance, income statement, balance sheet, general ledger and cash flow from posted journals."</p>
            </div>
        </div>

        if company_id.is_some() {
            if invalid_range {
                <div class="notice">"Start date must be on or before end date. Filters were ignored."</div>
            }
            <section class="panel" style="margin-bottom:18px;">
                <div class="filter-bar">
                    <form method="GET" action="/reports" class="filter-bar" style="padding:0;border:0;background:none;">
                        <label>"From"<input type="date" name="from" value=(from.map(|d| d.to_string()).unwrap_or_default())></label>
                        <label>"To"<input type="date" name="to" value=(to.map(|d| d.to_string()).unwrap_or_default())></label>
                        <button class="button" type="submit">"Apply filter"</button>
                        <a class="button button-secondary" href="/reports">"Clear"</a>
                    </form>
                    <div class="report-links">
                        <a class="csv-link" href=(format!("/v1/reports/trial-balance{}", csv_common))>"CSV: Trial Balance"</a>
                        <a class="csv-link" href=(format!("/v1/reports/income-statement{}", csv_common))>"CSV: Income Statement"</a>
                        <a class="csv-link" href=(format!("/v1/reports/balance-sheet{}", csv_common))>"CSV: Balance Sheet"</a>
                        <a class="csv-link" href=(format!("/v1/reports/general-ledger{}", csv_gl))>"CSV: General Ledger"</a>
                        <a class="csv-link" href=(format!("/v1/reports/cash-flow{}", csv_common))>"CSV: Cash Flow"</a>
                    </div>
                </div>
            </section>

            <section class="stats-grid">
                <article class="stat-card">
                    <div><p class="stat-label">"Total revenue"</p><strong class="stat-value">(total_revenue.to_string())</strong></div>
                </article>
                <article class="stat-card">
                    <div><p class="stat-label">"Net income"</p><strong class="stat-value">(net_income.to_string())</strong>
                    <span class="stat-note">"Revenue - Expense"</span></div>
                </article>
                <article class="stat-card">
                    <div><p class="stat-label">"Total assets"</p><strong class="stat-value">(total_assets.to_string())</strong>
                    <span class="stat-note">"As of " (to.unwrap_or_else(|| chrono::Utc::now().date_naive()).to_string())</span></div>
                </article>
                <article class="stat-card">
                    <div><p class="stat-label">"Net cash flow"</p><strong class="stat-value">(net_cash_flow.to_string())</strong>
                    <span class="stat-note">"Cash in - Cash out"</span></div>
                </article>
            </section>

            <section class="panel" style="margin-bottom:18px;">
                <div class="panel-heading"><div><p class="eyebrow">"Trial balance"</p><h2 class="panel-title">"All accounts"</h2></div></div>
                <div class="table-wrap">
                    <table>
                        <thead><tr><th>"Code"</th><th>"Account"</th><th>"Type"</th><th>"Debit"</th><th>"Credit"</th><th>"Balance"</th></tr></thead>
                        <tbody>
                            for row in &tb {
                                <tr>
                                    <td class="primary-cell">(row.code.clone())</td>
                                    <td>(row.name.clone())</td>
                                    <td>(row.account_type.clone())</td>
                                    <td>(row.debit.to_string())</td>
                                    <td>(row.credit.to_string())</td>
                                    <td>(row.balance.to_string())</td>
                                </tr>
                            }
                            <tr><td class="primary-cell">"Total"</td><td></td><td></td><td>(total_debit.to_string())</td><td>(total_credit.to_string())</td><td></td></tr>
                        </tbody>
                    </table>
                </div>
            </section>

            <section class="panel" style="margin-bottom:18px;">
                <div class="panel-heading"><div><p class="eyebrow">"Income statement"</p><h2 class="panel-title">"Revenue & expenses"</h2></div></div>
                <div class="table-wrap">
                    <table>
                        <thead><tr><th>"Code"</th><th>"Account"</th><th>"Type"</th><th>"Balance"</th></tr></thead>
                        <tbody>
                            for row in &revenue {
                                <tr><td class="primary-cell">(row.code.clone())</td><td>(row.name.clone())</td><td>"revenue"</td><td>(row.balance.to_string())</td></tr>
                            }
                            for row in &expense {
                                <tr><td class="primary-cell">(row.code.clone())</td><td>(row.name.clone())</td><td>"expense"</td><td>(row.balance.to_string())</td></tr>
                            }
                            <tr><td class="primary-cell">"Net income"</td><td></td><td></td><td>(net_income.to_string())</td></tr>
                        </tbody>
                    </table>
                </div>
            </section>

            <section class="panel" style="margin-bottom:18px;">
                <div class="panel-heading"><div><p class="eyebrow">"Balance sheet"</p><h2 class="panel-title">"Assets, liabilities & equity"</h2></div></div>
                <div class="table-wrap">
                    <table>
                        <thead><tr><th>"Section"</th><th>"Total"</th></tr></thead>
                        <tbody>
                            <tr><td class="primary-cell">"Assets"</td><td>(total_assets.to_string())</td></tr>
                            <tr><td class="primary-cell">"Liabilities"</td><td>(total_liabilities.to_string())</td></tr>
                            <tr><td class="primary-cell">"Equity"</td><td>(total_equity.to_string())</td></tr>
                            <tr><td class="primary-cell">"Liabilities + Equity"</td><td>((total_liabilities + total_equity).to_string())</td></tr>
                        </tbody>
                    </table>
                </div>
            </section>

            <section class="panel" style="margin-bottom:18px;">
                <div class="panel-heading">
                    <div><p class="eyebrow">"General ledger"</p><h2 class="panel-title">"Account detail with running balance"</h2></div>
                </div>
                <div class="filter-bar">
                    <form method="GET" action="/reports" class="form-grid" style="display:flex;align-items:end;gap:12px;">
                        if let Some(f) = from {
                            <input type="hidden" name="from" value=(f.to_string())>
                        }
                        if let Some(t) = to {
                            <input type="hidden" name="to" value=(t.to_string())>
                        }
                        <label>"Account"
                            <select name="account_id">
                                for a in &account_options {
                                    if query.account_id == Some(a.id) {
                                        <option value=(a.id.to_string()) selected="selected">(format!("{} — {}", a.code, a.name))</option>
                                    } else {
                                        <option value=(a.id.to_string())>(format!("{} — {}", a.code, a.name))</option>
                                    }
                                }
                            </select>
                        </label>
                        <button class="button" type="submit">"View ledger"</button>
                    </form>
                </div>
                <div class="table-wrap">
                    <table>
                        <thead><tr><th>"Date"</th><th>"Entry no."</th><th>"Description"</th><th>"Debit"</th><th>"Credit"</th><th>"Balance"</th></tr></thead>
                        <tbody>
                            <tr><td class="primary-cell">"Opening"</td><td></td><td></td><td></td><td></td><td>(gl_opening.to_string())</td></tr>
                            for line in &gl_lines {
                                <tr>
                                    <td>(line.entry_date.to_string())</td>
                                    <td class="primary-cell">(line.entry_no.clone())</td>
                                    <td>(line.description.clone().or_else(|| line.memo.clone()).unwrap_or_default())</td>
                                    <td>(line.debit.to_string())</td>
                                    <td>(line.credit.to_string())</td>
                                    <td>(line.balance.to_string())</td>
                                </tr>
                            }
                            <tr><td class="primary-cell">"Closing"</td><td></td><td></td><td></td><td></td><td>(gl_closing.to_string())</td></tr>
                        </tbody>
                    </table>
                </div>
            </section>

            <section class="panel">
                <div class="panel-heading"><div><p class="eyebrow">"Cash flow"</p><h2 class="panel-title">"Cash receipts and payments"</h2></div></div>
                <div class="table-wrap">
                    <table>
                        <thead><tr><th>"Date"</th><th>"Entry no."</th><th>"Direction"</th><th>"Cash account"</th><th>"Counterpart"</th><th>"Amount"</th></tr></thead>
                        <tbody>
                            for line in &cash_lines {
                                <tr>
                                    <td>(line.entry_date.to_string())</td>
                                    <td class="primary-cell">(line.entry_no.clone())</td>
                                    <td><span class=(if line.direction == "in" { "cash-direction cash-in" } else { "cash-direction cash-out" })>(line.direction.clone())</span></td>
                                    <td>(line.cash_account_code.clone())</td>
                                    <td>(format!("{} {}", line.counterpart_code, line.counterpart_name))</td>
                                    <td class="amount">(line.amount.to_string())</td>
                                </tr>
                            }
                            <tr><td class="primary-cell">"Total inflow"</td><td></td><td></td><td></td><td></td><td>(total_inflow.to_string())</td></tr>
                            <tr><td class="primary-cell">"Total outflow"</td><td></td><td></td><td></td><td></td><td>(total_outflow.to_string())</td></tr>
                            <tr><td class="primary-cell">"Net cash flow"</td><td></td><td></td><td></td><td></td><td>(net_cash_flow.to_string())</td></tr>
                        </tbody>
                    </table>
                </div>
            </section>
        } else {
            <section class="panel empty-state"><strong>"Select a company workspace"</strong><p><a class="button" href="/login">"Sign in"</a></p></section>
        }
    })
}
