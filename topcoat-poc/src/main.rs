use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

use chrono::NaiveDate;
use serde::Deserialize;
use sqlx::{FromRow, PgPool, postgres::PgPoolOptions};
use topcoat::{
    Result,
    context::{Cx, context},
    cookie::CookieLayer,
    router::{
        Router, Slot,
        content::Form,
        error::{SeeOther, see_other},
        href, layout, page, route,
    },
    session::{self, TokenHash},
    view::{View, view},
};
use uuid::Uuid;

#[derive(FromRow)]
struct AccountRow {
    code: String,
    name: String,
    account_type: String,
    is_active: bool,
}

#[derive(FromRow)]
struct JournalRow {
    entry_no: String,
    entry_date: NaiveDate,
    memo: Option<String>,
    status: String,
}

#[derive(Deserialize)]
struct LoginForm {
    company_id: Uuid,
}

#[derive(Debug)]
struct SessionRecord {
    company_id: Uuid,
    expires_at: SystemTime,
}

#[derive(Debug, Default)]
struct SessionDatabase {
    sessions: Mutex<HashMap<TokenHash, SessionRecord>>,
}

impl SessionDatabase {
    fn create(&self, session: session::Session, company_id: Uuid) {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                session.token_hash,
                SessionRecord {
                    company_id,
                    expires_at: session.expires_at,
                },
            );
    }

    fn read(&self, token_hash: &TokenHash) -> Option<Uuid> {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(token_hash)
            .filter(|record| record.expires_at > SystemTime::now())
            .map(|record| record.company_id)
    }

    fn delete(&self, token_hash: &TokenHash) {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(token_hash);
    }
}

async fn current_company(cx: &Cx) -> Result<Option<Uuid>> {
    let Some(token_hash) = session::token_hash(cx).await? else {
        return Ok(None);
    };

    let database = context::<SessionDatabase>(cx);
    Ok(database.read(&token_hash))
}

#[tokio::main]
async fn main() {
    dotenvy::from_filename("../.env")
        .or_else(|_| dotenvy::from_filename(".env"))
        .ok();

    let database_url = std::env::var("DATABASE_URL").expect("DATABASE_URL not set");
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(&database_url)
        .await
        .expect("failed to connect to PostgreSQL");

    topcoat::start(
        Router::builder()
            .with(pool)
            .with(SessionDatabase::default())
            .layer(CookieLayer::new())
            .layout(root_layout)
            .page(dashboard)
            .page(accounts)
            .page(journals)
            .page(login)
            .route(login_submit)
            .route(logout)
            .route(health)
            .build(),
    )
    .await
    .expect("Topcoat server failed");
}

#[layout("/")]
async fn root_layout(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                <title>"Accounting - Topcoat POC"</title>
                topcoat::dev::script()
            </head>
            <body>
                <nav>
                    <strong>"Accounting"</strong>
                    " | "
                    <a href="/">"Dashboard"</a>
                    " | "
                    <a href="/accounts">"Chart of Accounts"</a>
                        " | "
                        <a href="/journals">"Journals"</a>
                        " | "
                        <a href="/login">"Login"</a>
                </nav>
                <main>(slot)</main>
            </body>
        </html>
    })
}

#[page("/")]
async fn dashboard(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let company_id = current_company(cx).await?;
    let totals = match company_id {
        Some(company_id) => {
            let account_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM accounts WHERE company_id = $1"
            )
            .bind(company_id)
            .fetch_one(pool)
            .await?;

            let journal_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM journal_entries WHERE company_id = $1"
            )
            .bind(company_id)
            .fetch_one(pool)
            .await?;

            Some((account_count, journal_count))
        }
        None => None,
    };

    Ok(view! {
        <h1>"Accounting Dashboard"</h1>
        if let Some((account_count, journal_count)) = totals {
            <section>
                <p>"Accounts: " (account_count)</p>
                <p>"Journal entries: " (journal_count)</p>
            </section>
        } else {
            <p>"Login with a company ID to view company totals."</p>
        }
    })
}

#[page("/accounts")]
async fn accounts(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let company_id = current_company(cx).await?;
    let accounts = match company_id {
        Some(company_id) => sqlx::query_as::<_, AccountRow>(
            r#"
            SELECT code, name, account_type, is_active
            FROM accounts
            WHERE company_id = $1
            ORDER BY code
            LIMIT 100
                "#,
            )
            .bind(company_id)
        .fetch_all(pool)
        .await?,
        None => Vec::new(),
    };

    Ok(view! {
        <h1>"Chart of Accounts"</h1>
        if company_id.is_some() {
            <table>
                <thead>
                    <tr>
                        <th>"Code"</th>
                        <th>"Name"</th>
                        <th>"Type"</th>
                        <th>"Active"</th>
                    </tr>
                </thead>
                <tbody>
                    for account in accounts {
                        <tr>
                            <td>(account.code)</td>
                            <td>(account.name)</td>
                            <td>(account.account_type)</td>
                            <td>
                                if account.is_active {
                                    "Yes"
                                } else {
                                    "No"
                                }
                            </td>
                        </tr>
                    }
                </tbody>
            </table>
        } else {
            <p>"Login with a company ID to view accounts."</p>
        }
    })
}

#[page("/journals")]
async fn journals(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let company_id = current_company(cx).await?;
    let journals = match company_id {
        Some(company_id) => sqlx::query_as::<_, JournalRow>(
            r#"
            SELECT entry_no, entry_date, memo, status
            FROM journal_entries
            WHERE company_id = $1
            ORDER BY entry_date DESC, entry_no DESC
            LIMIT 100
            "#,
        )
        .bind(company_id)
        .fetch_all(pool)
        .await?,
        None => Vec::new(),
    };

    Ok(view! {
        <h1>"Journal Entries"</h1>
        if company_id.is_some() {
            <table>
                <thead>
                    <tr>
                        <th>"Entry No"</th>
                        <th>"Date"</th>
                        <th>"Memo"</th>
                        <th>"Status"</th>
                    </tr>
                </thead>
                <tbody>
                    for journal in journals {
                        <tr>
                            <td>(journal.entry_no)</td>
                            <td>(journal.entry_date.format("%Y-%m-%d").to_string())</td>
                            <td>
                                if let Some(memo) = journal.memo {
                                    (memo)
                                } else {
                                    "-"
                                }
                            </td>
                            <td>(journal.status)</td>
                        </tr>
                    }
                </tbody>
            </table>
        } else {
            <p>"Login with a company ID to view journal entries."</p>
        }
    })
}

#[page("/login")]
async fn login(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <h1>"Topcoat POC Login"</h1>
        <p>"This proof of concept uses a company ID only. Production authentication is not yet implemented."</p>
        <form method="POST" action=(href!(login_submit))>
            <label>
                "Company ID"
                <input
                    name="company_id"
                    required="true"
                    placeholder="UUID"
                >
            </label>
            <button type="submit">"Login"</button>
        </form>
    })
}

#[route(POST "/login")]
async fn login_submit(cx: &Cx, Form(form): Form<LoginForm>) -> Result<SeeOther> {
    let pool = context::<PgPool>(cx);
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM companies WHERE id = $1)"
    )
    .bind(form.company_id)
    .fetch_one(pool)
    .await?;

    if !exists {
        return Ok(see_other(href!(login).resolve(cx)));
    }

    let session = session::start(cx).await?;
    context::<SessionDatabase>(cx).create(session, form.company_id);

    Ok(see_other(href!(dashboard).resolve(cx)))
}

#[route(POST "/logout")]
async fn logout(cx: &Cx) -> Result<SeeOther> {
    if let Some(token_hash) = session::stop(cx).await? {
        context::<SessionDatabase>(cx).delete(&token_hash);
    }

    Ok(see_other(href!(login).resolve(cx)))
}

#[route(GET "/api/health")]
async fn health(cx: &Cx) -> Result<&'static str> {
    let pool = context::<PgPool>(cx);
    sqlx::query("SELECT 1").execute(pool).await?;
    Ok("ok")
}
