//! REST API untuk kas masuk/keluar (double-entry).
//!
//! Sebelumnya alur ini hanya tersedia lewat form UI; handler di sini membuka
//! endpoint `/v1/cash-flows` dengan validasi company, akun kas aset, dan
//! penomoran otomatis yang sama dengan UI.

use axum::{
    extract::{Extension, Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::{app::AppState, audit, auth::AuthUser, error::AppError, models::journal::JournalLine};

#[derive(Debug, FromRow, Serialize)]
pub struct CashFlowEntry {
    pub id: Uuid,
    pub company_id: Uuid,
    pub entry_no: String,
    pub entry_date: NaiveDate,
    pub memo: Option<String>,
    pub status: String,
    pub entry_type: String,
    pub reference: Option<String>,
    pub cash_account_id: Uuid,
    pub counterpart_account_id: Uuid,
    pub cash_amount: Decimal,
}

#[derive(Deserialize)]
pub struct CashFlowReq {
    pub entry_no: Option<String>,
    pub entry_date: NaiveDate,
    pub memo: Option<String>,
    pub reference: Option<String>,
    pub direction: String,
    pub cash_account_id: Uuid,
    pub counterpart_account_id: Uuid,
    pub amount: Decimal,
}

#[derive(Deserialize)]
pub struct CashFlowQuery {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub direction: Option<String>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_cash_flows).post(create_cash_flow))
        .route(
            "/{id}",
            get(get_cash_flow)
                .put(update_cash_flow)
                .delete(delete_cash_flow),
        )
        .route("/{id}/post", post(post_cash_flow))
}

async fn list_cash_flows(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<CashFlowQuery>,
) -> Result<Json<Vec<CashFlowEntry>>, AppError> {
    let limit = q.limit.unwrap_or(50);
    let offset = q.offset.unwrap_or(0);
    if !(1..=200).contains(&limit) || offset < 0 {
        return Err(AppError::BadRequest(
            "limit must be between 1 and 200 and offset cannot be negative".to_string(),
        ));
    }
    if let (Some(from), Some(to)) = (q.from, q.to) {
        if from > to {
            return Err(AppError::BadRequest("from must be <= to".to_string()));
        }
    }
    if let Some(dir) = q.direction.as_deref() {
        if !matches!(dir, "cash_in" | "cash_out") {
            return Err(AppError::BadRequest(
                "direction must be cash_in or cash_out".to_string(),
            ));
        }
    }

    let rows = sqlx::query_as::<_, CashFlowEntry>(
        r#"
        SELECT id, company_id, entry_no, entry_date, memo, status, entry_type,
               reference, cash_account_id, counterpart_account_id, cash_amount
        FROM journal_entries
        WHERE company_id = $1
          AND deleted_at IS NULL
          AND entry_type IN ('cash_in', 'cash_out')
          AND ($2::text IS NULL OR entry_type = $2)
          AND ($3::date IS NULL OR entry_date >= $3)
          AND ($4::date IS NULL OR entry_date <= $4)
        ORDER BY entry_date DESC, entry_no DESC
        LIMIT $5 OFFSET $6
        "#,
    )
    .bind(user.company_id)
    .bind(q.direction)
    .bind(q.from)
    .bind(q.to)
    .bind(limit)
    .bind(offset)
    .fetch_all(&st.db)
    .await?;

    Ok(Json(rows))
}

async fn get_cash_flow(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let entry = sqlx::query_as::<_, CashFlowEntry>(
        r#"
        SELECT id, company_id, entry_no, entry_date, memo, status, entry_type,
               reference, cash_account_id, counterpart_account_id, cash_amount
        FROM journal_entries
        WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL
          AND entry_type IN ('cash_in', 'cash_out')
        "#,
    )
    .bind(id)
    .bind(user.company_id)
    .fetch_optional(&st.db)
    .await?
    .ok_or(AppError::NotFound)?;

    let lines = fetch_lines(&st.db, id).await?;
    Ok(Json(serde_json::json!({ "entry": entry, "lines": lines })))
}

async fn create_cash_flow(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Json(req): Json<CashFlowReq>,
) -> Result<Json<CashFlowEntry>, AppError> {
    user.require_write()?;
    validate_request(&req)?;

    let mut tx = st.db.begin().await?;
    validate_cash_accounts(&mut tx, user.company_id, &req).await?;
    let entry_no = match req
        .entry_no
        .as_deref()
        .map(str::trim)
        .filter(|entry_no| !entry_no.is_empty())
    {
        Some(entry_no) => entry_no.to_string(),
        None => {
            let prefix = if req.direction == "cash_in" {
                "CI"
            } else {
                "CO"
            };
            sqlx::query_scalar::<_, String>("SELECT next_journal_number($1, $2, $3)")
                .bind(user.company_id)
                .bind(req.entry_date)
                .bind(prefix)
                .fetch_one(&mut *tx)
                .await?
        }
    };

    let entry = sqlx::query_as::<_, CashFlowEntry>(
        r#"
        INSERT INTO journal_entries
            (company_id, entry_no, entry_date, memo, reference, status, entry_type,
             cash_account_id, counterpart_account_id, cash_amount, created_by)
        VALUES ($1, $2, $3, $4, $5, 'draft', $6, $7, $8, $9, $10)
        RETURNING id, company_id, entry_no, entry_date, memo, status, entry_type,
                  reference, cash_account_id, counterpart_account_id, cash_amount
        "#,
    )
    .bind(user.company_id)
    .bind(&entry_no)
    .bind(req.entry_date)
    .bind(req.memo.as_deref().map(str::trim))
    .bind(req.reference.as_deref().map(str::trim))
    .bind(&req.direction)
    .bind(req.cash_account_id)
    .bind(req.counterpart_account_id)
    .bind(req.amount)
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?;

    replace_lines(&mut tx, entry.id, &req).await?;
    tx.commit().await?;

    audit::record(
        &st.db,
        &user,
        "create",
        "cash_flow",
        Some(entry.id),
        serde_json::json!({
            "entry_no": entry_no,
            "entry_type": entry.entry_type,
            "amount": entry.cash_amount
        }),
    )
    .await;
    Ok(Json(entry))
}

async fn update_cash_flow(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
    Json(req): Json<CashFlowReq>,
) -> Result<Json<CashFlowEntry>, AppError> {
    user.require_write()?;
    validate_request(&req)?;

    let mut tx = st.db.begin().await?;
    validate_cash_accounts(&mut tx, user.company_id, &req).await?;
    let entry_no = req
        .entry_no
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let entry = sqlx::query_as::<_, CashFlowEntry>(
        r#"
        UPDATE journal_entries
        SET entry_no = COALESCE($1, entry_no), entry_date = $2, memo = $3,
            reference = $4, entry_type = $5, cash_account_id = $6,
            counterpart_account_id = $7, cash_amount = $8
        WHERE id = $9 AND company_id = $10 AND status = 'draft'
          AND deleted_at IS NULL AND entry_type IN ('cash_in', 'cash_out')
        RETURNING id, company_id, entry_no, entry_date, memo, status, entry_type,
                  reference, cash_account_id, counterpart_account_id, cash_amount
        "#,
    )
    .bind(entry_no)
    .bind(req.entry_date)
    .bind(req.memo.as_deref().map(str::trim))
    .bind(req.reference.as_deref().map(str::trim))
    .bind(&req.direction)
    .bind(req.cash_account_id)
    .bind(req.counterpart_account_id)
    .bind(req.amount)
    .bind(id)
    .bind(user.company_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::BadRequest(
        "Only active draft cash transactions in this company can be edited".to_string(),
    ))?;

    replace_lines(&mut tx, id, &req).await?;
    tx.commit().await?;

    audit::record(
        &st.db,
        &user,
        "update",
        "cash_flow",
        Some(id),
        serde_json::json!({ "entry_no": entry.entry_no, "amount": entry.cash_amount }),
    )
    .await;
    Ok(Json(entry))
}

async fn delete_cash_flow(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    user.require_write()?;
    let result = sqlx::query(
        r#"
        UPDATE journal_entries SET deleted_at = now()
        WHERE id = $1 AND company_id = $2 AND status = 'draft'
          AND deleted_at IS NULL AND entry_type IN ('cash_in', 'cash_out')
        "#,
    )
    .bind(id)
    .bind(user.company_id)
    .execute(&st.db)
    .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::BadRequest(
            "Only active draft cash transactions in this company can be deleted".to_string(),
        ));
    }
    audit::record(
        &st.db,
        &user,
        "delete",
        "cash_flow",
        Some(id),
        serde_json::json!({}),
    )
    .await;
    Ok(Json(serde_json::json!({ "status": "deleted", "id": id })))
}

async fn post_cash_flow(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    user.require_write()?;
    let owned = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM journal_entries
            WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL
              AND entry_type IN ('cash_in', 'cash_out')
        )
        "#,
    )
    .bind(id)
    .bind(user.company_id)
    .fetch_one(&st.db)
    .await?;
    if !owned {
        return Err(AppError::NotFound);
    }

    sqlx::query("SELECT post_journal_entry($1)")
        .bind(id)
        .execute(&st.db)
        .await?;

    audit::record(
        &st.db,
        &user,
        "post",
        "cash_flow",
        Some(id),
        serde_json::json!({}),
    )
    .await;
    Ok(Json(serde_json::json!({ "status": "posted", "id": id })))
}

fn validate_request(req: &CashFlowReq) -> Result<(), AppError> {
    if !matches!(req.direction.as_str(), "cash_in" | "cash_out") {
        return Err(AppError::BadRequest(
            "Direction must be cash_in or cash_out".to_string(),
        ));
    }
    if req.amount <= Decimal::ZERO {
        return Err(AppError::BadRequest(
            "Amount must be greater than zero".to_string(),
        ));
    }
    if req.cash_account_id == req.counterpart_account_id {
        return Err(AppError::BadRequest(
            "Cash and counterpart accounts must be different".to_string(),
        ));
    }
    Ok(())
}

async fn validate_cash_accounts(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    company_id: Uuid,
    req: &CashFlowReq,
) -> Result<(), AppError> {
    let cash_valid = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM accounts
            WHERE id = $1 AND company_id = $2 AND account_type = 'asset'
              AND is_active AND deleted_at IS NULL
        )
        "#,
    )
    .bind(req.cash_account_id)
    .bind(company_id)
    .fetch_one(&mut **tx)
    .await?;
    let counterpart_valid = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM accounts
            WHERE id = $1 AND company_id = $2 AND is_active AND deleted_at IS NULL
        )
        "#,
    )
    .bind(req.counterpart_account_id)
    .bind(company_id)
    .fetch_one(&mut **tx)
    .await?;
    if !cash_valid || !counterpart_valid {
        return Err(AppError::BadRequest(
            "Choose active accounts belonging to the current company; cash account must be an asset"
                .to_string(),
        ));
    }
    Ok(())
}

async fn replace_lines(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    entry_id: Uuid,
    req: &CashFlowReq,
) -> Result<(), AppError> {
    sqlx::query("DELETE FROM journal_lines WHERE journal_entry_id = $1")
        .bind(entry_id)
        .execute(&mut **tx)
        .await?;

    let (cash_debit, cash_credit, cp_debit, cp_credit) = if req.direction == "cash_in" {
        (req.amount, Decimal::ZERO, Decimal::ZERO, req.amount)
    } else {
        (Decimal::ZERO, req.amount, req.amount, Decimal::ZERO)
    };
    let mut builder = sqlx::QueryBuilder::new(
        "INSERT INTO journal_lines (journal_entry_id, account_id, description, debit, credit) ",
    );
    builder.push_values(
        [
            (
                req.cash_account_id,
                "Cash movement",
                cash_debit,
                cash_credit,
            ),
            (
                req.counterpart_account_id,
                "Counterpart",
                cp_debit,
                cp_credit,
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

async fn fetch_lines(pool: &PgPool, entry_id: Uuid) -> Result<Vec<JournalLine>, AppError> {
    Ok(sqlx::query_as::<_, JournalLine>(
        r#"
        SELECT jl.id, jl.account_id, a.code AS account_code, a.name AS account_name,
               jl.description, jl.debit, jl.credit
        FROM journal_lines jl
        JOIN accounts a ON a.id = jl.account_id
        WHERE jl.journal_entry_id = $1
        ORDER BY a.code
        "#,
    )
    .bind(entry_id)
    .fetch_all(pool)
    .await?)
}
