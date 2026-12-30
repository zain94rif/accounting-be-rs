//! Integration tests against a real PostgreSQL schema.
//!
//! Opt in with `RUN_DB_TESTS=1` and set `DATABASE_URL` to an isolated test
//! database/schema (e.g.
//! `postgres://postgres:@localhost:5432/postgres?options=-csearch_path=akutansi_test,public`).
//! Without the opt-in these tests are skipped so `cargo test` never mutates a
//! development or production database by accident.

use accounting_be::{app, db};
use argon2::{
    password_hash::{PasswordHasher, SaltString},
    Argon2,
};
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

struct Fixture {
    app: Router,
    pool: PgPool,
    company_id: Uuid,
    cookie: String,
    cash_id: Uuid,
    revenue_id: Uuid,
    expense_id: Uuid,
}

async fn setup() -> Option<Fixture> {
    if std::env::var("RUN_DB_TESTS").as_deref() != Ok("1")
        || std::env::var_os("DATABASE_URL").is_none()
    {
        eprintln!("skipping DB integration test: set RUN_DB_TESTS=1 and DATABASE_URL to a test DB");
        return None;
    }
    let pool = db::create_pool().await.expect("connect to test DB");
    db::run_migrations(&pool).await.expect("run migrations");

    let company_id = Uuid::new_v4();
    sqlx::query("INSERT INTO companies (id, name) VALUES ($1, 'Integration Test Co')")
        .bind(company_id)
        .execute(&pool)
        .await
        .unwrap();

    let salt = SaltString::generate(&mut argon2::password_hash::rand_core::OsRng);
    let hash = Argon2::default()
        .hash_password(b"secret123", &salt)
        .unwrap()
        .to_string();
    let email = format!("admin-{company_id}@local");
    sqlx::query(
        "INSERT INTO users (company_id, email, password_hash, role) VALUES ($1, $2, $3, 'admin')",
    )
    .bind(company_id)
    .bind(&email)
    .bind(hash)
    .execute(&pool)
    .await
    .unwrap();

    let cash_id = create_account(&pool, company_id, "1000", "Cash at Bank", "asset", "debit").await;
    let revenue_id = create_account(
        &pool,
        company_id,
        "4000",
        "Sales Revenue",
        "revenue",
        "credit",
    )
    .await;
    let expense_id = create_account(
        &pool,
        company_id,
        "5000",
        "Office Supplies",
        "expense",
        "debit",
    )
    .await;

    let frontend = accounting_topcoat_poc::router(pool.clone());
    let app = app::build_app(pool.clone(), frontend);

    let (status, response, headers) = send_raw(
        &app,
        "POST",
        "/api/v1/login",
        None,
        Some(json!({ "email": email, "password": "secret123" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login failed: {response}");
    let cookie = headers
        .get("set-cookie")
        .expect("session cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    Some(Fixture {
        app,
        pool,
        company_id,
        cookie,
        cash_id,
        revenue_id,
        expense_id,
    })
}

async fn create_account(
    pool: &PgPool,
    company_id: Uuid,
    code: &str,
    name: &str,
    account_type: &str,
    normal_balance: &str,
) -> Uuid {
    sqlx::query_scalar(
        r#"
        INSERT INTO accounts (company_id, code, name, account_type, normal_balance)
        VALUES ($1, $2, $3, $4, $5) RETURNING id
        "#,
    )
    .bind(company_id)
    .bind(code)
    .bind(name)
    .bind(account_type)
    .bind(normal_balance)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_cash_journal(
    pool: &PgPool,
    company_id: Uuid,
    cash_id: Uuid,
    counterpart_id: Uuid,
    entry_date: &str,
    direction: &str,
    amount: &str,
) {
    let entry_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO journal_entries
          (company_id, entry_no, entry_date, memo, status, entry_type,
           cash_account_id, counterpart_account_id, cash_amount)
        VALUES ($1, $2, $3::date, 'Cash movement', 'draft', $4, $5, $6, $7::numeric)
        RETURNING id
        "#,
    )
    .bind(company_id)
    .bind(format!("CF-TEST-{}-{direction}", Uuid::new_v4()))
    .bind(entry_date)
    .bind(direction)
    .bind(cash_id)
    .bind(counterpart_id)
    .bind(amount)
    .fetch_one(pool)
    .await
    .unwrap();

    let (cash_debit, cash_credit) = if direction == "cash_in" {
        (amount, "0.00")
    } else {
        ("0.00", amount)
    };
    let (cp_debit, cp_credit) = if direction == "cash_in" {
        ("0.00", amount)
    } else {
        (amount, "0.00")
    };
    for (account_id, debit, credit) in [
        (cash_id, cash_debit, cash_credit),
        (counterpart_id, cp_debit, cp_credit),
    ] {
        sqlx::query(
            "INSERT INTO journal_lines (journal_entry_id, account_id, debit, credit) VALUES ($1, $2, $3::numeric, $4::numeric)",
        )
        .bind(entry_id)
        .bind(account_id)
        .bind(debit)
        .bind(credit)
        .execute(pool)
        .await
        .unwrap();
    }
    sqlx::query("UPDATE journal_entries SET status = 'posted', posted_at = now() WHERE id = $1")
        .bind(entry_id)
        .execute(pool)
        .await
        .unwrap();
}

async fn send_raw(
    app: &Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, String, axum::http::HeaderMap) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        builder = builder.header("cookie", cookie);
    }
    let body = match body {
        Some(json) => {
            builder = builder.header("content-type", "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap(), headers)
}

impl Fixture {
    async fn get(&self, uri: &str) -> (StatusCode, String) {
        let (status, body, _) = send_raw(&self.app, "GET", uri, Some(&self.cookie), None).await;
        (status, body)
    }

    async fn post(&self, uri: &str, body: Value) -> (StatusCode, String) {
        let (status, body, _) =
            send_raw(&self.app, "POST", uri, Some(&self.cookie), Some(body)).await;
        (status, body)
    }

    async fn put(&self, uri: &str, body: Value) -> (StatusCode, String) {
        let (status, body, _) =
            send_raw(&self.app, "PUT", uri, Some(&self.cookie), Some(body)).await;
        (status, body)
    }

    async fn cleanup(self) {
        // Posted journal lines are immutable until the parent entry is set back
        // to draft; closed periods also lock entries, so reopen first.
        sqlx::query("UPDATE accounting_periods SET status = 'open' WHERE company_id = $1")
            .bind(self.company_id)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE journal_entries SET status = 'draft' WHERE company_id = $1")
            .bind(self.company_id)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM journal_entries WHERE company_id = $1")
            .bind(self.company_id)
            .execute(&self.pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM companies WHERE id = $1")
            .bind(self.company_id)
            .execute(&self.pool)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn reports_json_and_csv_match_posted_journals() {
    let Some(fx) = setup().await else { return };

    let journal = json!({
        "entry_date": "2026-06-15",
        "memo": "Cash sale",
        "lines": [
            { "account_id": fx.cash_id, "debit": "1000.00", "credit": "0.00" },
            { "account_id": fx.revenue_id, "debit": "0.00", "credit": "1000.00" }
        ]
    });
    let (status, body) = fx.post("/v1/journals", journal.clone()).await;
    assert_eq!(status, StatusCode::OK, "create journal: {body}");
    let entry_id = serde_json::from_str::<Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, body) = fx
        .post(&format!("/v1/journals/{entry_id}/post"), json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "post journal: {body}");

    seed_cash_journal(
        &fx.pool,
        fx.company_id,
        fx.cash_id,
        fx.expense_id,
        "2026-06-16",
        "cash_out",
        "250.00",
    )
    .await;

    let (status, body) = fx.get("/v1/reports/trial-balance").await;
    assert_eq!(status, StatusCode::OK);
    let tb: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(tb["total_debit"], json!(1250.0));
    assert_eq!(tb["total_credit"], json!(1250.0));

    let (status, body) = fx.get("/v1/reports/income-statement").await;
    assert_eq!(status, StatusCode::OK);
    let is: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(is["net_income"], json!(750.0));

    let (status, body) = fx.get("/v1/reports/balance-sheet").await;
    assert_eq!(status, StatusCode::OK);
    let bs: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(bs["total_assets"], json!(750.0));

    let (status, body) = fx
        .get(&format!(
            "/v1/reports/general-ledger?account_id={}",
            fx.cash_id
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "general ledger: {body}");
    let gl: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(gl["opening_balance"], json!(0.0));
    assert_eq!(gl["closing_balance"], json!(750.0));
    assert_eq!(gl["lines"].as_array().unwrap().len(), 2);

    let (status, body) = fx.get("/v1/reports/cash-flow").await;
    assert_eq!(status, StatusCode::OK);
    let cf: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(cf["total_inflow"], json!(0.0));
    assert_eq!(cf["total_outflow"], json!(250.0));
    assert_eq!(cf["net_cash_flow"], json!(-250.0));

    let (status, body) = fx.get("/v1/reports/cash-flow?format=csv").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.starts_with("date,entry_no,direction,cash_account_code"));
    assert!(body.contains("2026-06-16"));

    let (status, _) = fx.get("/v1/reports/general-ledger").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = fx
        .get("/v1/reports/trial-balance?from=2026-07-01&to=2026-06-01")
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Filtered GL: opening balance reflects entries before `from`, closing stays correct.
    let (status, body) = fx
        .get(&format!(
            "/v1/reports/general-ledger?account_id={}&from=2026-06-16",
            fx.cash_id
        ))
        .await;
    assert_eq!(status, StatusCode::OK);
    let gl_from: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(gl_from["opening_balance"], json!(1000.0));
    assert_eq!(gl_from["closing_balance"], json!(750.0));
    assert_eq!(gl_from["lines"].as_array().unwrap().len(), 1);

    fx.cleanup().await;
}

#[tokio::test]
async fn period_close_checks_drafts_and_locks_journals() {
    let Some(fx) = setup().await else { return };

    let (status, body) = fx
        .post(
            "/v1/periods",
            json!({ "name": "2026 Q2", "start_date": "2026-04-01", "end_date": "2026-06-30" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "create period: {body}");
    let period_id = serde_json::from_str::<Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let journal = json!({
        "entry_date": "2026-06-10",
        "memo": "Draft entry",
        "lines": [
            { "account_id": fx.cash_id, "debit": "100.00", "credit": "0.00" },
            { "account_id": fx.revenue_id, "debit": "0.00", "credit": "100.00" }
        ]
    });
    let (status, body) = fx.post("/v1/journals", journal).await;
    assert_eq!(status, StatusCode::OK, "create draft: {body}");
    let entry_id = serde_json::from_str::<Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = fx
        .post(&format!("/v1/periods/{period_id}/close"), json!({}))
        .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "expected draft guard: {body}"
    );
    assert!(body.contains("draft"));

    let (status, body) = fx
        .post(&format!("/v1/journals/{entry_id}/post"), json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "post draft: {body}");

    let (status, body) = fx
        .post(&format!("/v1/periods/{period_id}/close"), json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "close period: {body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["status"],
        "closed"
    );

    let (status, body) = fx
        .post(
            "/v1/journals",
            json!({
                "entry_date": "2026-05-05",
                "memo": "Late entry",
                "lines": [
                    { "account_id": fx.cash_id, "debit": "10.00", "credit": "0.00" },
                    { "account_id": fx.revenue_id, "debit": "0.00", "credit": "10.00" }
                ]
            }),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "closed period must reject: {body}"
    );

    fx.cleanup().await;
}

#[tokio::test]
async fn auth_isolation_and_role_checks() {
    let Some(fx) = setup().await else { return };

    let (status, _, _) = send_raw(&fx.app, "GET", "/v1/accounts", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // A viewer in the same company can read but cannot mutate.
    let salt = SaltString::generate(&mut argon2::password_hash::rand_core::OsRng);
    let hash = Argon2::default()
        .hash_password(b"viewerpass", &salt)
        .unwrap()
        .to_string();
    let viewer_email = format!("viewer-{company_id}@local", company_id = fx.company_id);
    sqlx::query(
        "INSERT INTO users (company_id, email, password_hash, role) VALUES ($1, $2, $3, 'viewer')",
    )
    .bind(fx.company_id)
    .bind(&viewer_email)
    .bind(hash)
    .execute(&fx.pool)
    .await
    .unwrap();
    let (status, _, headers) = send_raw(
        &fx.app,
        "POST",
        "/api/v1/login",
        None,
        Some(json!({ "email": viewer_email, "password": "viewerpass" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let viewer_cookie = headers
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let (status, body, _) = send_raw(
        &fx.app,
        "POST",
        "/v1/accounts",
        Some(&viewer_cookie),
        Some(json!({
            "code": "1999", "name": "Blocked", "account_type": "asset", "normal_balance": "debit"
        })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "viewer must be read-only: {body}"
    );

    // Another company's data is never returned for this session.
    let other_company = Uuid::new_v4();
    sqlx::query("INSERT INTO companies (id, name) VALUES ($1, 'Other Co')")
        .bind(other_company)
        .execute(&fx.pool)
        .await
        .unwrap();
    let other_account = create_account(
        &fx.pool,
        other_company,
        "9000",
        "Other Account",
        "asset",
        "debit",
    )
    .await;
    let (status, body) = fx.get("/v1/accounts").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body.contains(&other_account.to_string()));

    sqlx::query("DELETE FROM companies WHERE id = $1")
        .bind(other_company)
        .execute(&fx.pool)
        .await
        .unwrap();
    fx.cleanup().await;
}

#[tokio::test]
async fn cash_flow_api_crud_and_report_integration() {
    let Some(fx) = setup().await else { return };

    let req = json!({
        "entry_date": "2026-08-01",
        "memo": "Customer receipt",
        "direction": "cash_in",
        "cash_account_id": fx.cash_id,
        "counterpart_account_id": fx.revenue_id,
        "amount": "400.00"
    });
    let (status, body) = fx.post("/v1/cash-flows", req.clone()).await;
    assert_eq!(status, StatusCode::OK, "create cash flow: {body}");
    let entry_id = serde_json::from_str::<Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = fx.get(&format!("/v1/cash-flows/{entry_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let detail: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(detail["entry"]["entry_type"], "cash_in");
    assert_eq!(detail["entry"]["status"], "draft");
    assert_eq!(detail["lines"].as_array().unwrap().len(), 2);

    let (status, body) = fx
        .put(
            &format!("/v1/cash-flows/{entry_id}"),
            json!({
                "entry_date": "2026-08-02",
                "memo": "Updated receipt",
                "direction": "cash_in",
                "cash_account_id": fx.cash_id,
                "counterpart_account_id": fx.revenue_id,
                "amount": "450.00"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "update cash flow: {body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["cash_amount"],
        json!(450.0)
    );

    let (status, body) = fx
        .post(&format!("/v1/cash-flows/{entry_id}/post"), json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "post cash flow: {body}");

    let (status, body) = fx
        .get("/v1/reports/cash-flow?from=2026-08-01&to=2026-08-31")
        .await;
    assert_eq!(status, StatusCode::OK);
    let cf: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(cf["total_inflow"], json!(450.0));
    assert_eq!(cf["net_cash_flow"], json!(450.0));

    let (status, body) = fx.get("/v1/cash-flows?direction=cash_out").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&body)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let (status, body) = fx
        .post(
            "/v1/cash-flows",
            json!({
                "entry_date": "2026-08-03",
                "direction": "cash_out",
                "cash_account_id": fx.cash_id,
                "counterpart_account_id": fx.cash_id,
                "amount": "10.00"
            }),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "same account must be rejected: {body}"
    );

    let (status, body) = fx
        .post(
            "/v1/cash-flows",
            json!({
                "entry_date": "2026-08-03",
                "direction": "sideways",
                "cash_account_id": fx.cash_id,
                "counterpart_account_id": fx.expense_id,
                "amount": "10.00"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bad direction: {body}");

    fx.cleanup().await;
}

#[tokio::test]
async fn audit_log_records_mutations_and_is_append_only() {
    let Some(fx) = setup().await else { return };

    let (status, body) = fx
        .post(
            "/v1/accounts",
            json!({
                "code": "1200",
                "name": "Accounts Receivable",
                "account_type": "asset",
                "normal_balance": "debit"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "create account: {body}");
    let account_id = serde_json::from_str::<Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, body) = fx
        .post(
            "/v1/cash-flows",
            json!({
                "entry_date": "2026-09-01",
                "direction": "cash_in",
                "cash_account_id": fx.cash_id,
                "counterpart_account_id": fx.revenue_id,
                "amount": "300.00"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "create cash flow: {body}");
    let cash_id = serde_json::from_str::<Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, body) = fx
        .post(&format!("/v1/cash-flows/{cash_id}/post"), json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "post cash flow: {body}");

    let (status, body) = fx.get("/v1/audit-logs").await;
    assert_eq!(status, StatusCode::OK, "list audit logs: {body}");
    let logs: Vec<Value> = serde_json::from_str(&body).unwrap();
    assert!(logs
        .iter()
        .any(|row| row["action"] == "login" && row["entity_type"] == "user"));
    assert!(logs.iter().any(|row| row["action"] == "create"
        && row["entity_type"] == "account"
        && row["entity_id"] == json!(account_id)
        && row["details"]["code"] == json!("1200")
        && row["details"]["password_hash"].is_null()));
    assert!(logs
        .iter()
        .any(|row| row["action"] == "create" && row["entity_type"] == "cash_flow"));
    assert!(logs
        .iter()
        .any(|row| row["action"] == "post" && row["entity_type"] == "cash_flow"));
    assert!(logs
        .iter()
        .all(|row| row["company_id"] == json!(fx.company_id)));

    // Filters & validation
    let (status, body) = fx
        .get("/v1/audit-logs?action=post&entity_type=cash_flow")
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_str::<Vec<Value>>(&body).unwrap().len(), 1);
    let (status, _) = fx.get("/v1/audit-logs?limit=999").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Append-only enforcement at the DB level (also covers UI writes).
    let update = sqlx::query("UPDATE audit_logs SET action = 'tamper' WHERE company_id = $1")
        .bind(fx.company_id)
        .execute(&fx.pool)
        .await;
    assert!(update.is_err(), "audit log UPDATE must be rejected");
    let delete = sqlx::query("DELETE FROM audit_logs WHERE company_id = $1")
        .bind(fx.company_id)
        .execute(&fx.pool)
        .await;
    assert!(delete.is_err(), "audit log DELETE must be rejected");

    // Audit trail is scoped to the session's company.
    let other_company = Uuid::new_v4();
    sqlx::query("INSERT INTO companies (id, name) VALUES ($1, 'Other Audit Co')")
        .bind(other_company)
        .execute(&fx.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO audit_logs (company_id, actor_email, action, entity_type) \
         VALUES ($1, 'other@local', 'login', 'user')",
    )
    .bind(other_company)
    .execute(&fx.pool)
    .await
    .unwrap();
    let (status, body) = fx.get("/v1/audit-logs").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body.contains("other@local"));

    sqlx::query("DELETE FROM companies WHERE id = $1")
        .bind(other_company)
        .execute(&fx.pool)
        .await
        .unwrap();
    fx.cleanup().await;
}
