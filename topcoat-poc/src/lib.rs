use std::time::Duration;

use argon2::PasswordVerifier;
use topcoat::cookie::Cookies as _;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Deserialize;
use sqlx::{FromRow, PgPool};
use topcoat::{
    Result,
    context::{Cx, context},
    cookie::CookieLayer,
    router::{
        Router, Slot,
        content::Form,
        error::{SeeOther, see_other},
        href, layout, page, query_params, route,
    },
    view::{View, view},
};
use uuid::Uuid;

macro_rules! bail {
    ($message:expr) => {
        return Err(topcoat::Error::msg($message))
    };
}

#[derive(FromRow)]
struct AccountRow {
    id: Uuid,
    code: String,
    name: String,
    account_type: String,
    normal_balance: String,
    is_active: bool,
}

#[derive(Clone, FromRow)]
struct AccountOptionRow {
    id: Uuid,
    code: String,
    name: String,
    account_type: String,
}

#[derive(FromRow)]
struct JournalRow {
    id: Uuid,
    entry_no: String,
    entry_date: NaiveDate,
    memo: Option<String>,
    status: String,
    entry_type: String,
}

#[derive(Deserialize)]
struct LoginForm {
    email: String,
    password: String,
}

#[derive(Deserialize)]
struct AccountCreateForm {
    code: String,
    name: String,
    account_type: String,
    normal_balance: String,
}

#[derive(Deserialize)]
struct AccountUpdateForm {
    id: Uuid,
    code: String,
    name: String,
    account_type: String,
    normal_balance: String,
    is_active: Option<String>,
}

#[derive(Deserialize)]
struct RecordIdForm {
    id: Uuid,
}

#[derive(Deserialize)]
struct CashFlowForm {
    id: Option<Uuid>,
    entry_no: Option<String>,
    entry_date: NaiveDate,
    reference: Option<String>,
    memo: Option<String>,
    direction: String,
    cash_account_id: Uuid,
    counterpart_account_id: Uuid,
    amount: Decimal,
}

#[derive(FromRow)]
struct CashFlowRow {
    id: Uuid,
    entry_no: String,
    entry_date: NaiveDate,
    reference: Option<String>,
    memo: Option<String>,
    status: String,
    direction: String,
    amount: Decimal,
    cash_account_id: Uuid,
    counterpart_account_id: Uuid,
    cash_account_name: String,
    counterpart_account_name: String,
}

const SESSION_COOKIE: &str = "accounting_session";
const SESSION_TTL: Duration = Duration::from_secs(12 * 60 * 60);

#[derive(sqlx::FromRow)]
struct CurrentUser {
    id: Uuid,
    company_id: Uuid,
    role: String,
    email: String,
}

async fn audit_record(
    pool: &PgPool,
    user: &CurrentUser,
    action: &str,
    entity_type: &str,
    entity_id: Option<Uuid>,
    details: serde_json::Value,
) {
    audit_record_actor(
        pool,
        user.company_id,
        Some(user.id),
        &user.email,
        action,
        entity_type,
        entity_id,
        details,
    )
    .await;
}

async fn audit_record_actor(
    pool: &PgPool,
    company_id: Uuid,
    actor_id: Option<Uuid>,
    actor_email: &str,
    action: &str,
    entity_type: &str,
    entity_id: Option<Uuid>,
    details: serde_json::Value,
) {
    let result = sqlx::query(
        r#"
        INSERT INTO audit_logs
          (company_id, actor_id, actor_email, action, entity_type, entity_id, details)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        "#,
    )
    .bind(company_id)
    .bind(actor_id)
    .bind(actor_email)
    .bind(action)
    .bind(entity_type)
    .bind(entity_id)
    .bind(details)
    .execute(pool)
    .await;
    if let Err(err) = result {
        eprintln!("failed to write audit log: {err}");
    }
}

fn session_cookie(cx: &Cx) -> Option<String> {
    topcoat::cookie::cookies(cx)
        .get(SESSION_COOKIE)
        .map(|cookie| cookie.value().to_string())
}

fn decode_hash(token: &str) -> Option<Vec<u8>> {
    if token.len() != 64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(32);
    for chunk in token.as_bytes().chunks_exact(2) {
        bytes.push(u8::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()?);
    }
    Some(bytes)
}

async fn current_user(cx: &Cx) -> Result<Option<CurrentUser>> {
    let Some(token) = session_cookie(cx) else {
        return Ok(None);
    };
    let Some(hash) = decode_hash(&token) else {
        return Ok(None);
    };
    let pool = context::<PgPool>(cx);
    let user = sqlx::query_as::<_, CurrentUser>(
        r#"
        SELECT u.id, u.company_id, u.role, u.email
        FROM sessions s
        JOIN users u ON u.id = s.user_id
        WHERE s.token_hash = $1 AND s.expires_at > now() AND u.is_active
        "#,
    )
    .bind(hash)
    .fetch_optional(pool)
    .await?;
    Ok(user)
}

async fn current_company(cx: &Cx) -> Result<Option<Uuid>> {
    Ok(current_user(cx).await?.map(|user| user.company_id))
}

pub fn router(pool: PgPool) -> Router {
    Router::builder()
        .with(pool)
        .layer(CookieLayer::new())
        .layout(root_layout)
        .page(dashboard)
        .page(accounts)
        .page(journals)
        .page(cash_flows)
        .page(reports_page)
        .page(periods_page)
        .page(login)
        .route(account_create)
        .route(account_update)
        .route(account_delete)
        .route(journal_post)
        .route(journal_delete)
        .route(journal_reverse)
        .route(cash_flow_create)
        .route(cash_flow_update)
        .route(cash_flow_delete)
        .route(cash_flow_post)
        .route(period_create)
        .route(period_close)
        .route(login_submit)
        .route(logout)
        .route(health)
        .build()
}

#[layout("/")]
async fn root_layout(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    let signed_in = current_company(cx).await?.is_some();
    const STYLES: &str = r#"
        :root {
            color-scheme: light;
            --ink: #17233b;
            --muted: #718096;
            --line: #e7ebf1;
            --canvas: #f5f7fb;
            --white: #ffffff;
            --navy: #172b4d;
            --blue: #3867d6;
            --blue-soft: #edf3ff;
            --green: #17856a;
            --green-soft: #e8f7f1;
            --amber: #a56a13;
            --amber-soft: #fff5df;
            font-family: Inter, ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
        }
        * { box-sizing: border-box; }
        body { margin: 0; background: var(--canvas); color: var(--ink); }
        a { color: inherit; text-decoration: none; }
        .app-shell { display: flex; min-height: 100vh; }
        .sidebar {
            width: 248px; flex: 0 0 248px; padding: 28px 18px;
            background: var(--navy); color: #d7e1f1; display: flex; flex-direction: column;
        }
        .brand { display: flex; align-items: center; gap: 12px; padding: 0 10px 34px; color: white; }
        .brand-mark {
            width: 38px; height: 38px; border-radius: 12px; display: grid; place-items: center;
            background: #527ce0; color: white; font-size: 13px; font-weight: 800; letter-spacing: .04em;
        }
        .brand-name { font-size: 15px; font-weight: 750; letter-spacing: -.02em; }
        .brand-caption { display: block; margin-top: 3px; color: #9fb0c9; font-size: 11px; font-weight: 450; }
        .nav-caption { padding: 0 11px; margin: 0 0 10px; color: #8093b0; font-size: 10px; font-weight: 750; letter-spacing: .13em; }
        .side-nav { display: grid; gap: 6px; }
        .nav-link {
            display: flex; align-items: center; gap: 12px; padding: 11px 12px; border-radius: 9px;
            color: #bfcbdd; font-size: 13px; font-weight: 550; transition: background .15s, color .15s;
        }
        .nav-link:hover, .nav-link.active { background: #293f63; color: white; }
        .nav-icon {
            display: grid; place-items: center; width: 25px; height: 25px; border-radius: 7px;
            background: #ffffff12; color: #dce7f7; font-size: 9px; font-weight: 800; letter-spacing: .02em;
        }
        .sidebar-foot { margin-top: auto; padding: 16px 10px 0; color: #91a2bc; font-size: 11px; line-height: 1.6; }
        .main-panel { min-width: 0; flex: 1; }
        .topbar {
            height: 76px; padding: 0 42px; display: flex; align-items: center; justify-content: space-between;
            background: var(--white); border-bottom: 1px solid var(--line);
        }
        .topbar-label { color: var(--muted); font-size: 12px; }
        .topbar-title { margin-top: 3px; color: var(--ink); font-size: 14px; font-weight: 700; }
        .topbar-right { display: flex; align-items: center; gap: 16px; }
        .online { display: flex; align-items: center; gap: 7px; color: var(--muted); font-size: 12px; }
        .online-dot { width: 7px; height: 7px; border-radius: 50%; background: #29a77c; }
        .avatar {
            width: 34px; height: 34px; border-radius: 50%; display: grid; place-items: center;
            background: #e9eef8; color: var(--navy); font-size: 11px; font-weight: 750;
        }
        .content { width: min(1180px, 100%); margin: 0 auto; padding: 38px 42px 56px; }
        .page-heading { display: flex; justify-content: space-between; align-items: flex-end; gap: 18px; margin-bottom: 26px; }
        .eyebrow { margin: 0 0 8px; color: var(--blue); font-size: 10px; font-weight: 800; letter-spacing: .14em; text-transform: uppercase; }
        h1 { margin: 0; color: var(--ink); font-size: clamp(24px, 3vw, 30px); line-height: 1.2; letter-spacing: -.04em; }
        .subheading { margin: 8px 0 0; color: var(--muted); font-size: 13px; line-height: 1.6; }
        .button {
            display: inline-flex; align-items: center; justify-content: center; gap: 8px;
            min-height: 39px; padding: 0 15px; border: 0; border-radius: 8px;
            background: var(--blue); color: white; font: inherit; font-size: 12px; font-weight: 700;
            cursor: pointer; box-shadow: 0 3px 8px #3867d626;
        }
        .button:hover { background: #2f59bd; }
        .button-secondary { background: var(--white); border: 1px solid var(--line); color: var(--ink); box-shadow: none; }
        .button-secondary:hover { background: #f8faff; }
        .stats-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px; margin-bottom: 22px; }
        .stat-card, .panel, .form-card {
            background: var(--white); border: 1px solid var(--line); border-radius: 12px;
            box-shadow: 0 4px 16px #1c31500a;
        }
        .stat-card { display: flex; justify-content: space-between; align-items: flex-start; min-height: 128px; padding: 21px 22px; }
        .stat-label { color: var(--muted); font-size: 12px; font-weight: 600; }
        .stat-value { display: block; margin-top: 12px; color: var(--ink); font-size: 30px; font-weight: 750; letter-spacing: -.04em; }
        .stat-note { display: block; margin-top: 5px; color: #91a0b4; font-size: 11px; }
        .stat-icon {
            width: 40px; height: 40px; border-radius: 11px; display: grid; place-items: center;
            background: var(--blue-soft); color: var(--blue); font-size: 11px; font-weight: 800;
        }
        .stat-icon.green { background: var(--green-soft); color: var(--green); }
        .panel { overflow: hidden; }
        .panel-heading { display: flex; justify-content: space-between; align-items: center; gap: 12px; padding: 19px 22px; border-bottom: 1px solid var(--line); }
        .panel-title { margin: 0; color: var(--ink); font-size: 14px; font-weight: 750; }
        .panel-caption { margin: 5px 0 0; color: var(--muted); font-size: 11px; }
        .text-link { color: var(--blue); font-size: 11px; font-weight: 700; }
        .table-wrap { width: 100%; overflow-x: auto; }
        table { width: 100%; border-collapse: collapse; text-align: left; }
        th { padding: 12px 20px; background: #fafbfd; color: #8794a8; font-size: 9px; font-weight: 800; letter-spacing: .1em; text-transform: uppercase; }
        td { padding: 14px 20px; border-top: 1px solid #eef1f5; color: #35445c; font-size: 12px; }
        tbody tr:hover { background: #fbfcff; }
        .primary-cell { color: var(--ink); font-weight: 700; }
        .status {
            display: inline-flex; align-items: center; padding: 5px 9px; border-radius: 999px;
            background: var(--amber-soft); color: var(--amber); font-size: 10px; font-weight: 750; text-transform: capitalize;
        }
        .status.posted, .status.closed { background: var(--green-soft); color: var(--green); }
        .status.draft, .status.open { background: var(--amber-soft); color: var(--amber); }
        .filter-bar { display: flex; flex-wrap: wrap; align-items: end; gap: 12px; padding: 16px 22px; border-bottom: 1px solid var(--line); background: #fafbfd; }
        .filter-bar label { display: grid; gap: 6px; color: #8794a8; font-size: 9px; font-weight: 800; letter-spacing: .1em; text-transform: uppercase; }
        .filter-bar input, .filter-bar select { min-height: 36px; }
        .filter-bar .button { min-height: 36px; }
        .report-links { display: flex; flex-wrap: wrap; gap: 10px; align-items: center; }
        .report-links a { font-size: 11px; font-weight: 700; color: var(--blue); }
        .csv-link { font-size: 10px; font-weight: 750; color: var(--blue); }
        .active-label { color: var(--green); font-size: 11px; font-weight: 700; }
        .inactive-label { color: #8995a7; font-size: 11px; font-weight: 650; }
        .empty-state { padding: 34px 20px; text-align: center; color: var(--muted); font-size: 12px; }
        .empty-state strong { display: block; margin-bottom: 6px; color: var(--ink); font-size: 14px; }
        .notice { margin-bottom: 18px; padding: 14px 16px; border: 1px solid #f3dfa9; border-radius: 9px; background: #fff9e9; color: #785719; font-size: 12px; line-height: 1.6; }
        .form-card { width: min(500px, 100%); padding: 28px; }
        .form-card label { display: grid; gap: 8px; margin: 20px 0 16px; color: #526179; font-size: 12px; font-weight: 700; }
        input { width: 100%; min-height: 42px; padding: 0 12px; border: 1px solid #dfe5ee; border-radius: 8px; color: var(--ink); font: inherit; font-size: 13px; outline: none; }
        input:focus { border-color: #7090e0; box-shadow: 0 0 0 3px #3867d61a; }
        .login-wrap { display: grid; place-items: center; min-height: 440px; }
        .login-card { width: min(460px, 100%); padding: 30px; background: var(--white); border: 1px solid var(--line); border-radius: 14px; box-shadow: 0 12px 36px #1c315012; }
        .login-card .brand-mark { margin-bottom: 24px; }
        .row-actions { display: inline-flex; align-items: center; gap: 7px; }
        .row-actions button, .danger-link { min-height: 30px; padding: 0 9px; font-size: 10px; }
        .danger-link { color: #b54747; border-color: #f0dada; }
        .inline-edit { padding: 14px 18px; border-top: 1px solid var(--line); background: #fafbfd; }
        .inline-edit summary { color: var(--blue); cursor: pointer; font-size: 11px; font-weight: 700; }
        .form-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px 14px; }
        .form-grid label { margin: 4px 0; }
        .form-grid .button { align-self: end; justify-self: start; }
        select { width: 100%; min-height: 42px; padding: 0 11px; border: 1px solid #dfe5ee; border-radius: 8px; background: white; color: var(--ink); font: inherit; font-size: 12px; }
        .cash-direction { display: inline-flex; align-items: center; padding: 5px 9px; border-radius: 999px; font-size: 10px; font-weight: 750; }
        .cash-in { color: var(--green); background: var(--green-soft); }
        .cash-out { color: #b54747; background: #fff0ef; }
        .amount { color: var(--ink); font-variant-numeric: tabular-nums; font-weight: 750; }
        @media (max-width: 820px) {
            .sidebar { width: 76px; flex-basis: 76px; padding: 20px 10px; }
            .brand { justify-content: center; padding: 0 0 28px; }
            .brand-copy, .nav-caption, .nav-text, .sidebar-foot { display: none; }
            .nav-link { justify-content: center; padding: 9px; }
            .nav-icon { width: 34px; height: 34px; }
            .topbar { height: 66px; padding: 0 22px; }
            .content { padding: 28px 22px 40px; }
        }
        @media (max-width: 560px) {
            .sidebar { width: 58px; flex-basis: 58px; padding: 16px 6px; }
            .brand-mark { width: 34px; height: 34px; }
            .topbar { padding: 0 14px; }
            .online { display: none; }
            .content { padding: 24px 14px 32px; }
            .page-heading { align-items: flex-start; flex-direction: column; }
            .stats-grid { grid-template-columns: 1fr; gap: 10px; }
            .stat-card { min-height: 112px; }
            .panel-heading { padding: 16px; }
            th, td { padding: 12px 14px; }
            .login-card { padding: 22px; }
            .form-grid { grid-template-columns: 1fr; }
        }
    "#;

    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                <meta name="theme-color" content="#172b4d">
                <title>"Ledgerly | Accounting"</title>
                <style>(STYLES)</style>
                topcoat::dev::script()
            </head>
            <body>
                <div class="app-shell">
                    <aside class="sidebar">
                        <a class="brand" href="/">
                            <span class="brand-mark">"L"</span>
                            <span class="brand-copy">
                                <span class="brand-name">"Ledgerly"</span>
                                <span class="brand-caption">"Accounting workspace"</span>
                            </span>
                        </a>
                        <p class="nav-caption">"WORKSPACE"</p>
                        <nav class="side-nav">
                            <a class="nav-link" href="/">
                                <span class="nav-icon">"OV"</span><span class="nav-text">"Overview"</span>
                            </a>
                            <a class="nav-link" href="/accounts">
                                <span class="nav-icon">"COA"</span><span class="nav-text">"Chart of Accounts"</span>
                            </a>
                            <a class="nav-link" href="/journals">
                                <span class="nav-icon">"JE"</span><span class="nav-text">"Journal Entries"</span>
                            </a>
                            <a class="nav-link" href="/cash-flows">
                                <span class="nav-icon">"CF"</span><span class="nav-text">"Cash In / Out"</span>
                            </a>
                            <a class="nav-link" href="/reports">
                                <span class="nav-icon">"RP"</span><span class="nav-text">"Reports"</span>
                            </a>
                            <a class="nav-link" href="/periods">
                                <span class="nav-icon">"PD"</span><span class="nav-text">"Periods"</span>
                            </a>
                        </nav>
                        <div class="sidebar-foot">"Simple accounting, clear numbers."</div>
                    </aside>
                    <div class="main-panel">
                        <header class="topbar">
                            <div>
                                <div class="topbar-label">"Accounting workspace"</div>
                                <div class="topbar-title">"Company ledger"</div>
                            </div>
                            <div class="topbar-right">
                                <a class="text-link" href="/login">"Account"</a>
                                <span class="online"><span class="online-dot"></span>"System online"</span>
                                <span class="avatar">"AC"</span>
                                if signed_in {
                                    <form method="POST" action=(href!(logout))>
                                        <button class="button button-secondary" type="submit">"Sign out"</button>
                                    </form>
                                }
                            </div>
                        </header>
                        <main class="content">(slot)</main>
                    </div>
                </div>
            </body>
        </html>
    })
}

#[page("/")]
async fn dashboard(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let company_id = current_company(cx).await?;
    let data = match company_id {
        Some(company_id) => {
            let account_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM accounts WHERE company_id = $1 AND deleted_at IS NULL",
            )
            .bind(company_id)
            .fetch_one(pool)
            .await?;

            let journal_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM journal_entries WHERE company_id = $1 AND deleted_at IS NULL",
            )
            .bind(company_id)
            .fetch_one(pool)
            .await?;

            let recent_journals = sqlx::query_as::<_, JournalRow>(
                r#"
                SELECT id, entry_no, entry_date, memo, status, entry_type
                FROM journal_entries
                WHERE company_id = $1 AND deleted_at IS NULL
                ORDER BY entry_date DESC, entry_no DESC
                LIMIT 5
                "#,
            )
            .bind(company_id)
            .fetch_all(pool)
            .await?;

            Some((account_count, journal_count, recent_journals))
        }
        None => None,
    };

    Ok(view! {
        <div class="page-heading">
            <div>
                <p class="eyebrow">"Overview"</p>
                <h1>"Good morning"</h1>
                <p class="subheading">"Here is what's happening with your books today."</p>
            </div>
            <a class="button" href="/journals">"View journal entries"</a>
        </div>
        if let Some((account_count, journal_count, recent_journals)) = data {
            <section class="stats-grid">
                <article class="stat-card">
                    <div>
                        <span class="stat-label">"Chart of accounts"</span>
                        <strong class="stat-value">(account_count)</strong>
                        <span class="stat-note">"Accounts in your ledger"</span>
                    </div>
                    <span class="stat-icon">"COA"</span>
                </article>
                <article class="stat-card">
                    <div>
                        <span class="stat-label">"Journal entries"</span>
                        <strong class="stat-value">(journal_count)</strong>
                        <span class="stat-note">"Draft and posted entries"</span>
                    </div>
                    <span class="stat-icon green">"JE"</span>
                </article>
            </section>
            <section class="panel">
                <div class="panel-heading">
                    <div>
                        <h2 class="panel-title">"Recent journal entries"</h2>
                        <p class="panel-caption">"Latest activity recorded in your books"</p>
                    </div>
                    <a class="text-link" href="/journals">"See all"</a>
                </div>
                if recent_journals.is_empty() {
                    <div class="empty-state">
                        <strong>"No journal entries yet"</strong>
                        "Journal activity will appear here once recorded."
                    </div>
                } else {
                    <div class="table-wrap">
                        <table>
                            <thead>
                                <tr><th>"Entry"</th><th>"Date"</th><th>"Description"</th><th>"Status"</th></tr>
                            </thead>
                            <tbody>
                                for journal in recent_journals {
                                    <tr>
                                        <td class="primary-cell">(journal.entry_no)</td>
                                        <td>(journal.entry_date.format("%Y-%m-%d").to_string())</td>
                                        <td>
                                            if let Some(memo) = journal.memo { (memo) } else { "-" }
                                        </td>
                                        <td>
                                            if journal.status == "posted" {
                                                <span class="status posted">(journal.status.clone())</span>
                                            } else {
                                                <span class="status draft">(journal.status.clone())</span>
                                            }
                                        </td>
                                    </tr>
                                }
                            </tbody>
                        </table>
                    </div>
                }
            </section>
        } else {
            <section class="panel empty-state">
                <strong>"Choose a company to get started"</strong>
                "Select a company workspace to view its accounting overview."
                <p><a class="button" href="/login">"Select company"</a></p>
            </section>
        }
    })
}

#[page("/accounts")]
async fn accounts(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let company_id = current_company(cx).await?;
    let accounts = match company_id {
        Some(company_id) => {
            sqlx::query_as::<_, AccountRow>(
                r#"
            SELECT id, code, name, account_type, normal_balance, is_active
            FROM accounts
            WHERE company_id = $1 AND deleted_at IS NULL
            ORDER BY code
            LIMIT 100
                "#,
            )
            .bind(company_id)
            .fetch_all(pool)
            .await?
        }
        None => Vec::new(),
    };

    Ok(view! {
        <div class="page-heading">
            <div>
                <p class="eyebrow">"Setup"</p>
                <h1>"Chart of Accounts"</h1>
                <p class="subheading">"A structured list of the accounts used to record your transactions."</p>
            </div>
        </div>
        if company_id.is_some() {
            <section class="panel">
                <div class="panel-heading">
                    <div>
                        <h2 class="panel-title">"Accounts"</h2>
                        <p class="panel-caption">"Showing up to 100 accounts, ordered by code"</p>
                    </div>
                    <span class="status posted">"Active workspace"</span>
                </div>
                if accounts.is_empty() {
                    <div class="empty-state">
                        <strong>"No accounts found"</strong>
                        "Accounts for this company will appear here."
                    </div>
                } else {
                    <div class="table-wrap">
                        <table>
                            <thead>
                                <tr>
                                    <th>"Code"</th>
                                    <th>"Account name"</th>
                                    <th>"Type"</th>
                                    <th>"Status"</th>
                                    <th>"Actions"</th>
                                </tr>
                            </thead>
                            <tbody>
                                for account in accounts {
                                    <tr>
                                        <td class="primary-cell">(account.code.clone())</td>
                                        <td>(account.name.clone())</td>
                                        <td>(account.account_type.clone())</td>
                                        <td>
                                            if account.is_active {
                                                <span class="active-label">"Active"</span>
                                            } else {
                                                <span class="inactive-label">"Inactive"</span>
                                            }
                                        </td>
                                        <td>
                                            <details>
                                                <summary>"Edit"</summary>
                                                <form method="POST" action=(href!(account_update)) class="inline-edit">
                                                    <input type="hidden" name="id" value=(account.id.to_string())>
                                                    <div class="form-grid">
                                                        <label>"Code"<input name="code" value=(account.code.clone()) required="true"></label>
                                                        <label>"Name"<input name="name" value=(account.name.clone()) required="true"></label>
                                                        <label>"Type"<input name="account_type" value=(account.account_type.clone()) required="true"></label>
                                                        <label>"Normal balance"<input name="normal_balance" value=(account.normal_balance.clone()) required="true"></label>
                                                        if account.is_active {
                                                            <input type="hidden" name="is_active" value="true">
                                                        }
                                                        <button class="button" type="submit">"Save changes"</button>
                                                    </div>
                                                </form>
                                            </details>
                                            <form method="POST" action=(href!(account_delete))>
                                                <input type="hidden" name="id" value=(account.id.to_string())>
                                                <button class="button button-secondary danger-link" type="submit">"Soft delete"</button>
                                            </form>
                                        </td>
                                    </tr>
                                }
                            </tbody>
                        </table>
                    </div>
                }
                <div class="inline-edit">
                    <h2 class="panel-title">"Add an account"</h2>
                    <form method="POST" action=(href!(account_create)) class="form-grid">
                        <label>"Code"<input name="code" required="true" placeholder="e.g. 1100"></label>
                        <label>"Name"<input name="name" required="true" placeholder="Account name"></label>
                        <label>
                            "Type"
                            <select name="account_type">
                                <option value="asset">"Asset"</option>
                                <option value="liability">"Liability"</option>
                                <option value="equity">"Equity"</option>
                                <option value="revenue">"Revenue"</option>
                                <option value="expense">"Expense"</option>
                            </select>
                        </label>
                        <label>
                            "Normal balance"
                            <select name="normal_balance">
                                <option value="debit">"Debit"</option>
                                <option value="credit">"Credit"</option>
                            </select>
                        </label>
                        <button class="button" type="submit">"Create account"</button>
                    </form>
                </div>
            </section>
        } else {
            <section class="panel empty-state">
                <strong>"Select a company workspace"</strong>
                "Choose a company to browse its chart of accounts."
                <p><a class="button" href="/login">"Select company"</a></p>
            </section>
        }
    })
}

#[route(POST "/accounts/create")]
async fn account_create(cx: &Cx, Form(form): Form<AccountCreateForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" { bail!("Read-only users cannot perform this action"); }
    let company_id = user.company_id;

    validate_account_fields(&form.account_type, &form.normal_balance)?;
    let pool = context::<PgPool>(cx);
    sqlx::query(
        r#"
        INSERT INTO accounts (company_id, code, name, account_type, normal_balance)
        VALUES ($1, $2, $3, $4, $5)
        "#,
    )
    .bind(company_id)
    .bind(form.code.trim())
    .bind(form.name.trim())
    .bind(form.account_type)
    .bind(form.normal_balance)
    .execute(pool)
    .await?;

    audit_record(
        pool,
        &user,
        "create",
        "account",
        None,
        serde_json::json!({ "code": form.code.trim(), "name": form.name.trim() }),
    )
    .await;
    Ok(see_other(href!(accounts).resolve(cx)))
}

#[route(POST "/accounts/update")]
async fn account_update(cx: &Cx, Form(form): Form<AccountUpdateForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" { bail!("Read-only users cannot perform this action"); }
    let company_id = user.company_id;

    validate_account_fields(&form.account_type, &form.normal_balance)?;
    let is_active = form.is_active.is_some();
    let pool = context::<PgPool>(cx);
    let result = sqlx::query(
        r#"
        UPDATE accounts
        SET code = $1, name = $2, account_type = $3, normal_balance = $4, is_active = $5
        WHERE id = $6 AND company_id = $7 AND deleted_at IS NULL
        "#,
    )
    .bind(form.code.trim())
    .bind(form.name.trim())
    .bind(form.account_type)
    .bind(form.normal_balance)
    .bind(is_active)
    .bind(form.id)
    .bind(company_id)
    .execute(pool)
    .await?;

    if result.rows_affected() == 0 {
        bail!("Account not found in current company");
    }
    audit_record(
        pool,
        &user,
        "update",
        "account",
        Some(form.id),
        serde_json::json!({ "code": form.code.trim(), "name": form.name.trim() }),
    )
    .await;

    Ok(see_other(href!(accounts).resolve(cx)))
}

#[route(POST "/accounts/delete")]
async fn account_delete(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" { bail!("Read-only users cannot perform this action"); }
    let company_id = user.company_id;

    let pool = context::<PgPool>(cx);
    let mut tx = pool.begin().await?;
    let used = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS(
            SELECT 1
            FROM journal_lines jl
            JOIN journal_entries je ON je.id = jl.journal_entry_id
            WHERE jl.account_id = $1 AND je.company_id = $2
        )
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .fetch_one(&mut *tx)
    .await?;

    if used {
        bail!("Account is used by journal entries; deactivate it instead");
    }

    let result = sqlx::query(
        r#"
        UPDATE accounts
        SET deleted_at = now(), is_active = false
        WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        bail!("Account not found in current company");
    }

    tx.commit().await?;
    audit_record(pool, &user, "delete", "account", Some(form.id), serde_json::json!({})).await;
    Ok(see_other(href!(accounts).resolve(cx)))
}

fn validate_account_fields(account_type: &str, normal_balance: &str) -> Result<()> {
    if !matches!(
        account_type,
        "asset" | "liability" | "equity" | "revenue" | "expense"
    ) {
        bail!("Invalid account type");
    }
    if !matches!(normal_balance, "debit" | "credit") {
        bail!("Invalid normal balance");
    }
    Ok(())
}

#[page("/journals")]
async fn journals(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let company_id = current_company(cx).await?;
    let journals = match company_id {
        Some(company_id) => {
            sqlx::query_as::<_, JournalRow>(
                r#"
            SELECT id, entry_no, entry_date, memo, status, entry_type
            FROM journal_entries
            WHERE company_id = $1 AND deleted_at IS NULL
            ORDER BY entry_date DESC, entry_no DESC
            LIMIT 100
            "#,
            )
            .bind(company_id)
            .fetch_all(pool)
            .await?
        }
        None => Vec::new(),
    };

    Ok(view! {
        <div class="page-heading">
            <div>
                <p class="eyebrow">"Transactions"</p>
                <h1>"Journal Entries"</h1>
                <p class="subheading">"Review the entries recorded in your accounting ledger."</p>
            </div>
        </div>
        if company_id.is_some() {
            <section class="panel">
                <div class="panel-heading">
                    <div>
                        <h2 class="panel-title">"All entries"</h2>
                        <p class="panel-caption">"Most recent 100 entries"</p>
                    </div>
                    <span class="status posted">"Ledger"</span>
                </div>
                if journals.is_empty() {
                    <div class="empty-state">
                        <strong>"No journal entries found"</strong>
                        "New entries will be listed here once recorded."
                    </div>
                } else {
                    <div class="table-wrap">
                        <table>
                            <thead>
                                <tr>
                                    <th>"Entry no."</th>
                                    <th>"Date"</th>
                                    <th>"Description"</th>
                                    <th>"Type"</th>
                                    <th>"Status"</th>
                                    <th>"Actions"</th>
                                </tr>
                            </thead>
                            <tbody>
                                for journal in journals {
                                    <tr>
                                        <td class="primary-cell">(journal.entry_no)</td>
                                        <td>(journal.entry_date.format("%Y-%m-%d").to_string())</td>
                                        <td>
                                            if let Some(memo) = journal.memo {
                                                (memo)
                                            } else {
                                                "-"
                                            }
                                        </td>
                                        <td>(journal.entry_type.clone())</td>
                                        <td>
                                            if journal.status == "posted" {
                                                <span class="status posted">(journal.status.clone())</span>
                                            } else {
                                                <span class="status draft">(journal.status.clone())</span>
                                            }
                                        </td>
                                        <td>
                                            if journal.status == "draft" {
                                                <form method="POST" action=(href!(journal_post))>
                                                    <input type="hidden" name="id" value=(journal.id.to_string())>
                                                    <button class="button button-secondary" type="submit">"Post"</button>
                                                </form>
                                                <form method="POST" action=(href!(journal_delete))>
                                                    <input type="hidden" name="id" value=(journal.id.to_string())>
                                                    <button class="button button-secondary danger-link" type="submit">"Soft delete"</button>
                                                </form>
                                            } else if journal.status == "posted" && journal.entry_type != "reversal" {
                                                <form method="POST" action=(href!(journal_reverse))>
                                                    <input type="hidden" name="id" value=(journal.id.to_string())>
                                                    <button class="button button-secondary" type="submit">"Reverse"</button>
                                                </form>
                                            }
                                        </td>
                                    </tr>
                                }
                            </tbody>
                        </table>
                    </div>
                }
            </section>
        } else {
            <section class="panel empty-state">
                <strong>"Select a company workspace"</strong>
                "Choose a company to view its journal entries."
                <p><a class="button" href="/login">"Select company"</a></p>
            </section>
        }
    })
}

#[page("/cash-flows")]
async fn cash_flows(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let company_id = current_company(cx).await?;
    let (account_options, flows) = match company_id {
        Some(company_id) => {
            let account_options = sqlx::query_as::<_, AccountOptionRow>(
                r#"
                SELECT id, code, name, account_type
                FROM accounts
                WHERE company_id = $1 AND deleted_at IS NULL AND is_active
                ORDER BY code
                "#,
            )
            .bind(company_id)
            .fetch_all(pool)
            .await?;

            let flows = sqlx::query_as::<_, CashFlowRow>(
                r#"
                SELECT e.id, e.entry_no, e.entry_date, e.reference, e.memo,
                       e.status, e.entry_type AS direction, e.cash_amount AS amount,
                       e.cash_account_id, e.counterpart_account_id,
                       cash.name AS cash_account_name,
                       counterpart.name AS counterpart_account_name
                FROM journal_entries e
                JOIN accounts cash ON cash.id = e.cash_account_id
                JOIN accounts counterpart ON counterpart.id = e.counterpart_account_id
                WHERE e.company_id = $1
                  AND e.deleted_at IS NULL
                  AND e.entry_type IN ('cash_in', 'cash_out')
                ORDER BY e.entry_date DESC, e.entry_no DESC
                LIMIT 100
                "#,
            )
            .bind(company_id)
            .fetch_all(pool)
            .await?;
            (account_options, flows)
        }
        None => (Vec::new(), Vec::new()),
    };

    Ok(view! {
        <div class="page-heading">
            <div>
                <p class="eyebrow">"Cash management"</p>
                <h1>"Cash in &amp; out"</h1>
                <p class="subheading">"Record receipts and payments; each transaction creates a balanced journal entry."</p>
            </div>
        </div>
        if company_id.is_some() {
            <section class="panel">
                <div class="panel-heading">
                    <div>
                        <h2 class="panel-title">"Record a cash transaction"</h2>
                        <p class="panel-caption">"Select the cash account, counterpart account, direction, and amount."</p>
                    </div>
                </div>
                <div class="inline-edit">
                    <form method="POST" action=(href!(cash_flow_create)) class="form-grid">
                        <label>"Entry number"<input name="entry_no" placeholder="Leave blank to generate automatically"></label>
                        <label>"Date"<input name="entry_date" type="date" required="true"></label>
                        <label>"Reference"<input name="reference" placeholder="Receipt or invoice no."></label>
                        <label>"Description"<input name="memo" required="true" placeholder="What was received or paid?"></label>
                        <label>
                            "Direction"
                            <select name="direction">
                                <option value="cash_in">"Cash in (receipt)"</option>
                                <option value="cash_out">"Cash out (payment)"</option>
                            </select>
                        </label>
                        <label>
                            "Cash account"
                            <select name="cash_account_id" required="true">
                                                <option value="">"Select cash account"</option>
                                                for account in &account_options {
                                                    if account.account_type == "asset" {
                                                        <option value=(account.id.to_string())>
                                                            (account.code.clone()) " - " (account.name.clone())
                                                        </option>
                                                    }
                                                }
                            </select>
                        </label>
                        <label>
                            "Category / counterpart account"
                            <select name="counterpart_account_id" required="true">
                                <option value="">"Select account"</option>
                                for account in &account_options {
                                    <option value=(account.id.to_string())>
                                        (account.code.clone()) " - " (account.name.clone())
                                    </option>
                                }
                            </select>
                        </label>
                        <label>"Amount"<input name="amount" type="number" step="0.01" min="0.01" required="true" placeholder="0.00"></label>
                        <button class="button" type="submit">"Save as draft"</button>
                    </form>
                </div>
            </section>
            <section class="panel" style="margin-top: 20px;">
                <div class="panel-heading">
                    <div>
                        <h2 class="panel-title">"Cash transactions"</h2>
                        <p class="panel-caption">"Showing the latest 100 receipts and payments"</p>
                    </div>
                </div>
                if flows.is_empty() {
                    <div class="empty-state">
                        <strong>"No cash transactions yet"</strong>
                        "Record a receipt or payment above to start tracking cash movement."
                    </div>
                } else {
                    <div class="table-wrap">
                        <table>
                            <thead>
                                <tr>
                                    <th>"Entry"</th>
                                    <th>"Date"</th>
                                    <th>"Direction"</th>
                                    <th>"Description"</th>
                                    <th>"Cash account"</th>
                                    <th>"Category"</th>
                                    <th>"Amount"</th>
                                    <th>"Status"</th>
                                    <th>"Actions"</th>
                                </tr>
                            </thead>
                            <tbody>
                                for flow in flows {
                                    <tr>
                                        <td class="primary-cell">(flow.entry_no.clone())</td>
                                        <td>(flow.entry_date.format("%Y-%m-%d").to_string())</td>
                                        <td>
                                            if flow.direction == "cash_in" {
                                                <span class="cash-direction cash-in">"Cash in"</span>
                                            } else {
                                                <span class="cash-direction cash-out">"Cash out"</span>
                                            }
                                        </td>
                                        <td>
                                            if let Some(memo) = &flow.memo { (memo) } else { "-" }
                                            if let Some(reference) = &flow.reference {
                                                <small class="stat-note">"Ref: " (reference)</small>
                                            }
                                        </td>
                                        <td>(flow.cash_account_name)</td>
                                        <td>(flow.counterpart_account_name)</td>
                                        <td class="amount">(flow.amount.to_string())</td>
                                        <td>
                                            if flow.status == "posted" {
                                                <span class="status posted">"Posted"</span>
                                            } else {
                                                <span class="status draft">"Draft"</span>
                                            }
                                        </td>
                                        <td>
                                            if flow.status == "draft" {
                                                <details>
                                                    <summary>"Edit"</summary>
                                                    <form method="POST" action=(href!(cash_flow_update)) class="inline-edit">
                                                        <input type="hidden" name="id" value=(flow.id.to_string())>
                                                        <div class="form-grid">
                                                            <label>"Entry number"<input name="entry_no" value=(flow.entry_no.clone()) required="true"></label>
                                                            <label>"Date"<input name="entry_date" type="date" value=(flow.entry_date.format("%Y-%m-%d").to_string()) required="true"></label>
                                                            <label>"Reference"<input name="reference" value=(flow.reference.clone().unwrap_or_default())></label>
                                                            <label>"Description"<input name="memo" value=(flow.memo.clone().unwrap_or_default()) required="true"></label>
                                                            <label>"Amount"<input name="amount" type="number" step="0.01" min="0.01" value=(flow.amount.to_string()) required="true"></label>
                                                                <label>
                                                                    "Direction"
                                                                    <select name="direction">
                                                                        if flow.direction == "cash_in" {
                                                                            <option value="cash_in" selected="true">"Cash in"</option>
                                                                            <option value="cash_out">"Cash out"</option>
                                                                        } else {
                                                                            <option value="cash_in">"Cash in"</option>
                                                                            <option value="cash_out" selected="true">"Cash out"</option>
                                                                        }
                                                                    </select>
                                                                </label>
                                                                <label>
                                                                    "Cash account"
                                                                    <select name="cash_account_id" required="true">
                                                                        for account in &account_options {
                                                                            if account.account_type == "asset" {
                                                                                if account.id == flow.cash_account_id {
                                                                                    <option value=(account.id.to_string()) selected="true">
                                                                                        (account.code.clone()) " - " (account.name.clone())
                                                                                    </option>
                                                                                } else {
                                                                                    <option value=(account.id.to_string())>
                                                                                        (account.code.clone()) " - " (account.name.clone())
                                                                                    </option>
                                                                                }
                                                                            }
                                                                        }
                                                                    </select>
                                                                </label>
                                                                <label>
                                                                    "Category / counterpart"
                                                                    <select name="counterpart_account_id" required="true">
                                                                        for account in &account_options {
                                                                            if account.id == flow.counterpart_account_id {
                                                                                <option value=(account.id.to_string()) selected="true">
                                                                                    (account.code.clone()) " - " (account.name.clone())
                                                                                </option>
                                                                            } else {
                                                                                <option value=(account.id.to_string())>
                                                                                    (account.code.clone()) " - " (account.name.clone())
                                                                                </option>
                                                                            }
                                                                        }
                                                                    </select>
                                                                </label>
                                                            <button class="button" type="submit">"Save changes"</button>
                                                        </div>
                                                    </form>
                                                </details>
                                                <form method="POST" action=(href!(cash_flow_post))>
                                                    <input type="hidden" name="id" value=(flow.id.to_string())>
                                                    <button class="button button-secondary" type="submit">"Post"</button>
                                                </form>
                                                <form method="POST" action=(href!(cash_flow_delete))>
                                                    <input type="hidden" name="id" value=(flow.id.to_string())>
                                                    <button class="button button-secondary danger-link" type="submit">"Soft delete"</button>
                                                </form>
                                            } else {
                                                <span class="stat-note">"Reverse from Journals"</span>
                                            }
                                        </td>
                                    </tr>
                                }
                            </tbody>
                        </table>
                    </div>
                }
            </section>
        } else {
            <section class="panel empty-state">
                <strong>"Select a company workspace"</strong>
                "Choose a company before recording or reviewing cash transactions."
                <p><a class="button" href="/login">"Select company"</a></p>
            </section>
        }
    })
}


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
async fn reports_page(cx: &Cx) -> Result<impl View> {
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
            if r.account_type == "revenue" { revenue.push(r); } else { expense.push(r); }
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
            let sign = if normal_balance == "debit" { Decimal::ONE } else { Decimal::NEGATIVE_ONE };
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
            if line.direction == "in" { total_inflow += line.amount; } else { total_outflow += line.amount; }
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

#[derive(FromRow)]
struct PeriodView {
    id: Uuid,
    name: String,
    start_date: NaiveDate,
    end_date: NaiveDate,
    status: String,
    closed_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Deserialize)]
struct PeriodCreateForm {
    name: String,
    start_date: NaiveDate,
    end_date: NaiveDate,
}

#[page("/periods")]
async fn periods_page(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let user = current_user(cx).await?;
    let periods = match &user {
        Some(user) => {
            sqlx::query_as::<_, PeriodView>(
                r#"
                SELECT id, name, start_date, end_date, status, closed_at
                FROM accounting_periods
                WHERE company_id = $1
                ORDER BY start_date DESC
                "#,
            )
            .bind(user.company_id)
            .fetch_all(pool)
            .await?
        }
        None => Vec::new(),
    };
    let can_write = user.as_ref().map(|u| u.role != "viewer").unwrap_or(false);
    let is_admin = user.as_ref().map(|u| u.role == "admin").unwrap_or(false);

    Ok(view! {
        <div class="page-heading">
            <div>
                <p class="eyebrow">"Close book"</p>
                <h1>"Accounting Periods"</h1>
                <p class="subheading">"Organize your books into periods and lock completed ones against changes."</p>
            </div>
        </div>

        if user.is_some() {
            <section class="panel" style="margin-bottom:18px;">
                <div class="panel-heading">
                    <div><p class="eyebrow">"Periods"</p><h2 class="panel-title">"Fiscal calendar"</h2></div>
                </div>
                if periods.is_empty() {
                    <div class="empty-state">
                        <strong>"No periods yet"</strong>
                        "Create a period to start tracking and closing your books."
                    </div>
                } else {
                    <div class="table-wrap">
                        <table>
                            <thead><tr><th>"Name"</th><th>"Start"</th><th>"End"</th><th>"Status"</th><th>"Closed at"</th><th>"Actions"</th></tr></thead>
                            <tbody>
                                for period in &periods {
                                    <tr>
                                        <td class="primary-cell">(period.name.clone())</td>
                                        <td>(period.start_date.to_string())</td>
                                        <td>(period.end_date.to_string())</td>
                                        <td><span class=(format!("status {}", period.status))>(period.status.clone())</span></td>
                                        <td>(period.closed_at.map(|d| d.to_rfc3339()).unwrap_or_default())</td>
                                        <td>
                                            if period.status == "open" && is_admin {
                                                <form method="POST" action=(href!(period_close))>
                                                    <input type="hidden" name="id" value=(period.id.to_string())>
                                                    <button class="button button-secondary danger-link" type="submit">"Close period"</button>
                                                </form>
                                            }
                                        </td>
                                    </tr>
                                }
                            </tbody>
                        </table>
                    </div>
                }
            </section>

            if can_write {
                <section class="panel">
                    <div class="panel-heading"><div><p class="eyebrow">"Setup"</p><h2 class="panel-title">"Create an accounting period"</h2></div></div>
                    <form method="POST" action=(href!(period_create)) class="form-grid" style="padding:20px 22px;">
                        <label>"Name"<input name="name" required="true" placeholder="e.g. 2026 Q1"></label>
                        <label>"Start date"<input type="date" name="start_date" required="true"></label>
                        <label>"End date"<input type="date" name="end_date" required="true"></label>
                        <button class="button" type="submit">"Create period"</button>
                    </form>
                </section>
            }
        } else {
            <section class="panel empty-state"><strong>"Select a company workspace"</strong><p><a class="button" href="/login">"Sign in"</a></p></section>
        }
    })
}

#[route(POST "/periods/create")]
async fn period_create(cx: &Cx, Form(form): Form<PeriodCreateForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" { bail!("Read-only users cannot perform this action"); }
    if form.name.trim().is_empty() { bail!("Period name is required"); }
    if form.start_date > form.end_date { bail!("Start date must be before end date"); }
    let pool = context::<PgPool>(cx);
    sqlx::query(
        r#"
        INSERT INTO accounting_periods (company_id, name, start_date, end_date, status)
        VALUES ($1, $2, $3, $4, 'open')
        "#,
    )
    .bind(user.company_id)
    .bind(form.name.trim())
    .bind(form.start_date)
    .bind(form.end_date)
    .execute(pool)
    .await?;
    audit_record(
        pool,
        &user,
        "create",
        "accounting_period",
        None,
        serde_json::json!({ "name": form.name.trim(), "start_date": form.start_date, "end_date": form.end_date }),
    )
    .await;
    Ok(see_other(href!(periods_page).resolve(cx)))
}

#[route(POST "/periods/close")]
async fn period_close(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role != "admin" { bail!("Only admins can close accounting periods"); }
    let pool = context::<PgPool>(cx);
    let mut tx = pool.begin().await?;
    let period = sqlx::query_as::<_, PeriodView>(
        r#"
        SELECT id, name, start_date, end_date, status, closed_at
        FROM accounting_periods
        WHERE id = $1 AND company_id = $2 AND status = 'open'
        FOR UPDATE
        "#,
    )
    .bind(form.id)
    .bind(user.company_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| topcoat::Error::msg("Period not found or already closed"))?;
    let drafts: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM journal_entries
        WHERE company_id = $1 AND status = 'draft' AND deleted_at IS NULL
          AND entry_date BETWEEN $2 AND $3
        "#,
    )
    .bind(user.company_id)
    .bind(period.start_date)
    .bind(period.end_date)
    .fetch_one(&mut *tx)
    .await?;
    if drafts > 0 {
        bail!("Cannot close period: draft journal entries still exist in this period. Post or delete them first.");
    }
    sqlx::query(
        r#"
        UPDATE accounting_periods
        SET status = 'closed', closed_at = now(), closed_by = $3
        WHERE id = $1 AND company_id = $2
        "#,
    )
    .bind(form.id)
    .bind(user.company_id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit_record(
        pool,
        &user,
        "close",
        "accounting_period",
        Some(form.id),
        serde_json::json!({ "name": period.name }),
    )
    .await;
    Ok(see_other(href!(periods_page).resolve(cx)))
}

#[route(POST "/journals/post")]
async fn journal_post(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" { bail!("Read-only users cannot perform this action"); }
    let company_id = user.company_id;
    let pool = context::<PgPool>(cx);
    let mut tx = pool.begin().await?;
    let exists = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM journal_entries
            WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL
        )
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .fetch_one(&mut *tx)
    .await?;
    if !exists {
        bail!("Journal entry not found in current company");
    }

    sqlx::query("SELECT post_journal_entry($1)")
        .bind(form.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    audit_record(pool, &user, "post", "journal_entry", Some(form.id), serde_json::json!({})).await;
    Ok(see_other(href!(journals).resolve(cx)))
}

#[route(POST "/journals/delete")]
async fn journal_delete(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" { bail!("Read-only users cannot perform this action"); }
    let company_id = user.company_id;
    let pool = context::<PgPool>(cx);
    let result = sqlx::query(
        r#"
        UPDATE journal_entries SET deleted_at = now()
        WHERE id = $1 AND company_id = $2 AND status = 'draft' AND deleted_at IS NULL
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        bail!("Only active draft entries in this company can be soft-deleted");
    }
    audit_record(pool, &user, "delete", "journal_entry", Some(form.id), serde_json::json!({})).await;
    Ok(see_other(href!(journals).resolve(cx)))
}

#[route(POST "/journals/reverse")]
async fn journal_reverse(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" { bail!("Read-only users cannot perform this action"); }
    let company_id = user.company_id;
    let pool = context::<PgPool>(cx);
    let mut tx = pool.begin().await?;
    let source = sqlx::query_as::<_, JournalRow>(
        r#"
        SELECT id, entry_no, entry_date, memo, status, entry_type
        FROM journal_entries
        WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL AND status = 'posted'
        FOR UPDATE
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        topcoat::Error::msg("Only active posted entries in this company can be reversed")
    })?;

    let reversal_exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM journal_entries WHERE reversal_of_id = $1 AND deleted_at IS NULL)",
    )
    .bind(form.id)
    .fetch_one(&mut *tx)
    .await?;
    if reversal_exists {
        bail!("This journal entry has already been reversed");
    }

    let reversal_id = Uuid::new_v4();
    let reversal_no = format!("REV-{}-{}", source.entry_no, &reversal_id.to_string()[..8]);
    sqlx::query(
        r#"
        INSERT INTO journal_entries
            (id, company_id, entry_no, entry_date, memo, status, entry_type,
             reference, reversal_of_id, created_by)
        VALUES ($1, $2, $3, CURRENT_DATE, $4, 'draft', 'reversal', $5, $6, $7)
        "#,
    )
    .bind(reversal_id)
    .bind(company_id)
    .bind(reversal_no)
    .bind(format!("Reversal of {}", source.entry_no))
    .bind(source.entry_no)
    .bind(form.id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r#"
        INSERT INTO journal_lines (journal_entry_id, account_id, description, debit, credit)
        SELECT $1, account_id, description, credit, debit
        FROM journal_lines WHERE journal_entry_id = $2
        "#,
    )
    .bind(reversal_id)
    .bind(form.id)
    .execute(&mut *tx)
    .await?;

    sqlx::query("SELECT post_journal_entry($1)")
        .bind(reversal_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    audit_record(
        pool,
        &user,
        "reverse",
        "journal_entry",
        Some(reversal_id),
        serde_json::json!({ "reversal_of": form.id }),
    )
    .await;
    Ok(see_other(href!(journals).resolve(cx)))
}

#[route(POST "/cash-flows/create")]
async fn cash_flow_create(cx: &Cx, Form(form): Form<CashFlowForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" { bail!("Read-only users cannot perform this action"); }
    let company_id = user.company_id;
    validate_cash_flow(&form)?;

    let pool = context::<PgPool>(cx);
    validate_cash_accounts(pool, company_id, &form).await?;

    let mut tx = pool.begin().await?;
    let prefix = if form.direction == "cash_in" {
        "CI"
    } else {
        "CO"
    };
    let entry_no = match form
        .entry_no
        .as_deref()
        .map(str::trim)
        .filter(|entry_no| !entry_no.is_empty())
    {
        Some(entry_no) => entry_no.to_string(),
        None => {
            sqlx::query_scalar::<_, String>("SELECT next_journal_number($1, $2, $3)")
                .bind(company_id)
                .bind(form.entry_date)
                .bind(prefix)
                .fetch_one(&mut *tx)
                .await?
        }
    };
    let entry_id = sqlx::query_scalar::<_, Uuid>(
        r#"
        INSERT INTO journal_entries
            (company_id, entry_no, entry_date, memo, reference, status, entry_type,
             cash_account_id, counterpart_account_id, cash_amount, created_by)
        VALUES ($1, $2, $3, $4, $5, 'draft', $6, $7, $8, $9, $10)
        RETURNING id
        "#,
    )
    .bind(company_id)
    .bind(&entry_no)
    .bind(form.entry_date)
    .bind(form.memo.as_deref().map(str::trim))
    .bind(form.reference.as_deref().map(str::trim))
    .bind(&form.direction)
    .bind(form.cash_account_id)
    .bind(form.counterpart_account_id)
    .bind(form.amount)
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?;

    insert_cash_lines(&mut tx, entry_id, &form).await?;
    tx.commit().await?;
    audit_record(
        pool,
        &user,
        "create",
        "cash_flow",
        Some(entry_id),
        serde_json::json!({ "entry_no": entry_no, "entry_type": form.direction, "amount": form.amount }),
    )
    .await;
    Ok(see_other(href!(cash_flows).resolve(cx)))
}

#[route(POST "/cash-flows/update")]
async fn cash_flow_update(cx: &Cx, Form(form): Form<CashFlowForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" { bail!("Read-only users cannot perform this action"); }
    let company_id = user.company_id;
    let entry_id = form
        .id
        .ok_or_else(|| topcoat::Error::msg("Missing cash-flow entry ID"))?;
    validate_cash_flow(&form)?;

    let pool = context::<PgPool>(cx);
    validate_cash_accounts(pool, company_id, &form).await?;
    let mut tx = pool.begin().await?;
    let entry_no = form
        .entry_no
        .as_deref()
        .map(str::trim)
        .filter(|entry_no| !entry_no.is_empty());
    let updated = sqlx::query(
        r#"
        UPDATE journal_entries
        SET entry_no = COALESCE($1, entry_no), entry_date = $2, reference = $3, memo = $4,
            entry_type = $5, cash_account_id = $6,
            counterpart_account_id = $7, cash_amount = $8
        WHERE id = $9 AND company_id = $10 AND status = 'draft'
          AND deleted_at IS NULL AND entry_type IN ('cash_in', 'cash_out')
        "#,
    )
    .bind(entry_no)
    .bind(form.entry_date)
    .bind(form.reference.as_deref().map(str::trim))
    .bind(form.memo.as_deref().map(str::trim))
    .bind(&form.direction)
    .bind(form.cash_account_id)
    .bind(form.counterpart_account_id)
    .bind(form.amount)
    .bind(entry_id)
    .bind(company_id)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        bail!("Only active draft cash transactions in this company can be edited");
    }

    sqlx::query("DELETE FROM journal_lines WHERE journal_entry_id = $1")
        .bind(entry_id)
        .execute(&mut *tx)
        .await?;
    insert_cash_lines(&mut tx, entry_id, &form).await?;
    tx.commit().await?;
    audit_record(
        pool,
        &user,
        "update",
        "cash_flow",
        Some(entry_id),
        serde_json::json!({ "entry_type": form.direction, "amount": form.amount }),
    )
    .await;
    Ok(see_other(href!(cash_flows).resolve(cx)))
}

#[route(POST "/cash-flows/delete")]
async fn cash_flow_delete(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" { bail!("Read-only users cannot perform this action"); }
    let company_id = user.company_id;
    let pool = context::<PgPool>(cx);
    let result = sqlx::query(
        r#"
        UPDATE journal_entries SET deleted_at = now()
        WHERE id = $1 AND company_id = $2 AND status = 'draft'
          AND deleted_at IS NULL AND entry_type IN ('cash_in', 'cash_out')
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        bail!("Only active draft cash transactions in this company can be deleted");
    }
    audit_record(pool, &user, "delete", "cash_flow", Some(form.id), serde_json::json!({})).await;
    Ok(see_other(href!(cash_flows).resolve(cx)))
}

#[route(POST "/cash-flows/post")]
async fn cash_flow_post(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" { bail!("Read-only users cannot perform this action"); }
    let company_id = user.company_id;
    let pool = context::<PgPool>(cx);
    let result = sqlx::query(
        r#"
        SELECT post_journal_entry(id)
        FROM journal_entries
        WHERE id = $1 AND company_id = $2
          AND entry_type IN ('cash_in', 'cash_out') AND deleted_at IS NULL
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        bail!("Cash transaction not found in current company");
    }
    audit_record(pool, &user, "post", "cash_flow", Some(form.id), serde_json::json!({})).await;
    Ok(see_other(href!(cash_flows).resolve(cx)))
}

async fn validate_cash_accounts(
    pool: &PgPool,
    company_id: Uuid,
    form: &CashFlowForm,
) -> Result<()> {
    if form.cash_account_id == form.counterpart_account_id {
        bail!("Cash and counterpart accounts must be different");
    }
    let valid_cash_account = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM accounts
            WHERE id = $1 AND company_id = $2 AND account_type = 'asset'
              AND is_active AND deleted_at IS NULL
        )
        "#,
    )
    .bind(form.cash_account_id)
    .bind(company_id)
    .fetch_one(pool)
    .await?;
    let valid_counterpart = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM accounts
            WHERE id = $1 AND company_id = $2 AND is_active AND deleted_at IS NULL
        )
        "#,
    )
    .bind(form.counterpart_account_id)
    .bind(company_id)
    .fetch_one(pool)
    .await?;
    if !valid_cash_account || !valid_counterpart {
        bail!(
            "Choose active accounts belonging to the current company; cash account must be an asset"
        );
    }
    Ok(())
}

fn validate_cash_flow(form: &CashFlowForm) -> Result<()> {
    if !matches!(form.direction.as_str(), "cash_in" | "cash_out") {
        bail!("Direction must be cash_in or cash_out");
    }
    if form.amount <= Decimal::ZERO {
        bail!("Amount must be greater than zero");
    }
    Ok(())
}

async fn insert_cash_lines(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    entry_id: Uuid,
    form: &CashFlowForm,
) -> Result<()> {
    let (cash_debit, cash_credit, counterpart_debit, counterpart_credit) =
        if form.direction == "cash_in" {
            (form.amount, Decimal::ZERO, Decimal::ZERO, form.amount)
        } else {
            (Decimal::ZERO, form.amount, form.amount, Decimal::ZERO)
        };
    let mut builder = sqlx::QueryBuilder::new(
        "INSERT INTO journal_lines (journal_entry_id, account_id, description, debit, credit) ",
    );
    builder.push_values(
        [
            (
                form.cash_account_id,
                "Cash movement",
                cash_debit,
                cash_credit,
            ),
            (
                form.counterpart_account_id,
                "Counterpart",
                counterpart_debit,
                counterpart_credit,
            ),
        ],
        |mut row, (account_id, description, debit, credit)| {
            row.push_bind(entry_id)
                .push_bind(account_id)
                .push_bind(description)
                .push_bind(debit)
                .push_bind(credit);
        },
    );
    builder.build().execute(&mut **tx).await?;
    Ok(())
}

#[page("/login")]
async fn login(cx: &Cx) -> Result<impl View> {
    let notice = if current_user(cx).await?.is_some() {
        "Signed in. Use the form to switch accounts."
    } else {
        "Sign in with your accounting user account."
    };
    Ok(view! {
        <div class="login-wrap">
            <section class="login-card">
                <span class="brand-mark">"L"</span>
                <p class="eyebrow">"Workspace"</p>
                <h1>"Sign in"</h1>
                <p class="subheading">"Open your company ledger."</p>
                <div class="notice">(notice)</div>
                <form method="POST" action=(href!(login_submit))>
                    <label>
                        "Email"
                        <input name="email" type="email" required="true" placeholder="you@company.com">
                    </label>
                    <label>
                        "Password"
                        <input name="password" type="password" required="true" placeholder="Password">
                    </label>
                    <button class="button" type="submit">"Sign in"</button>
                </form>
            </section>
        </div>
    })
}

#[route(POST "/login")]
async fn login_submit(cx: &Cx, Form(form): Form<LoginForm>) -> Result<SeeOther> {
    let pool = context::<PgPool>(cx);
    let row: Option<(Uuid, Uuid, String, Option<String>)> = sqlx::query_as(
        r#"
        SELECT id, company_id, email, password_hash
        FROM users
        WHERE lower(email) = lower($1) AND is_active
        "#,
    )
    .bind(form.email.trim())
    .fetch_optional(pool)
    .await?;

    let Some((user_id, company_id, email, stored_hash)) = row else {
        bail!("Invalid email or password");
    };
    let stored_hash = stored_hash.ok_or_else(|| topcoat::Error::msg("Invalid email or password"))?;
    let parsed = argon2::PasswordHash::new(&stored_hash)
        .map_err(|_| topcoat::Error::msg("Invalid stored password hash"))?;
    argon2::Argon2::default()
        .verify_password(form.password.as_bytes(), &parsed)
        .map_err(|_| topcoat::Error::msg("Invalid email or password"))?;

    let mut token_bytes = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut token_bytes);
    let token: String = token_bytes.iter().map(|b| format!("{b:02x}")).collect();
    let expires_at = chrono::Utc::now() + chrono::Duration::from_std(SESSION_TTL).unwrap();
    sqlx::query(
        r#"
        INSERT INTO sessions (token_hash, user_id, company_id, expires_at)
        VALUES ($1, $2, $3, $4)
        "#,
    )
    .bind(token_bytes.to_vec())
    .bind(user_id)
    .bind(company_id)
    .bind(expires_at)
    .execute(pool)
    .await?;
    sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
        .bind(user_id)
        .execute(pool)
        .await?;
    audit_record_actor(
        pool,
        company_id,
        Some(user_id),
        &email,
        "login",
        "user",
        Some(user_id),
        serde_json::json!({}),
    )
    .await;

    let mut cookie = topcoat::cookie::Cookie::new(SESSION_COOKIE, token);
    cookie.set_http_only(true);
    cookie.set_same_site(topcoat::cookie::SameSite::Lax);
    cookie.set_path("/");
    cookie.set_max_age(topcoat::cookie::time::Duration::seconds(SESSION_TTL.as_secs() as i64));
    if std::env::var("APP_ENV").as_deref() == Ok("production") {
        cookie.set_secure(true);
    }
    topcoat::cookie::cookies(cx).add(cookie);

    Ok(see_other(href!(dashboard).resolve(cx)))
}

#[route(POST "/logout")]
async fn logout(cx: &Cx) -> Result<SeeOther> {
    if let Some(token) = session_cookie(cx) {
        if let Some(hash) = decode_hash(&token) {
            let pool = context::<PgPool>(cx);
            let actor: Option<(Uuid, Uuid, String)> = sqlx::query_as(
                r#"
                SELECT u.company_id, u.id, u.email
                FROM sessions s JOIN users u ON u.id = s.user_id
                WHERE s.token_hash = $1
                "#,
            )
            .bind(hash.clone())
            .fetch_optional(pool)
            .await?;
            sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
                .bind(hash)
                .execute(pool)
                .await?;
            if let Some((company_id, actor_id, email)) = actor {
                audit_record_actor(
                    pool,
                    company_id,
                    Some(actor_id),
                    &email,
                    "logout",
                    "session",
                    None,
                    serde_json::json!({}),
                )
                .await;
            }
        }
    }
    let mut removal = topcoat::cookie::Cookie::new(SESSION_COOKIE, "");
    removal.set_path("/");
    removal.set_max_age(topcoat::cookie::time::Duration::ZERO);
    topcoat::cookie::cookies(cx).remove(removal);
    Ok(see_other(href!(login).resolve(cx)))
}

#[route(GET "/api/health")]
async fn health(cx: &Cx) -> Result<&'static str> {
    let pool = context::<PgPool>(cx);
    sqlx::query("SELECT 1").execute(pool).await?;
    Ok("ok")
}
