use axum::{
    extract::{Extension, Path, State},
    routing::post,
    Json, Router,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{app::AppState, audit, auth::AuthUser, error::AppError};

#[derive(Serialize, sqlx::FromRow)]
pub struct AccountingPeriod {
    pub id: Uuid,
    pub company_id: Uuid,
    pub name: String,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
    pub status: String,
    pub closed_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Deserialize)]
pub struct CreatePeriodReq {
    pub name: String,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", post(create_period).get(list_periods))
        .route("/{id}/close", post(close_period))
}

async fn list_periods(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
) -> Result<Json<Vec<AccountingPeriod>>, AppError> {
    let rows = sqlx::query_as::<_, AccountingPeriod>(
        r#"
        SELECT id, company_id, name, start_date, end_date, status, closed_at
        FROM accounting_periods
        WHERE company_id = $1
        ORDER BY start_date DESC
        "#,
    )
    .bind(user.company_id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(rows))
}

async fn create_period(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Json(req): Json<CreatePeriodReq>,
) -> Result<Json<AccountingPeriod>, AppError> {
    user.require_write()?;
    if req.name.trim().is_empty() {
        return Err(AppError::BadRequest("Period name is required".into()));
    }
    if req.start_date > req.end_date {
        return Err(AppError::BadRequest(
            "start_date must be <= end_date".into(),
        ));
    }
    let row = sqlx::query_as::<_, AccountingPeriod>(
        r#"
        INSERT INTO accounting_periods (company_id, name, start_date, end_date, status)
        VALUES ($1, $2, $3, $4, 'open')
        RETURNING id, company_id, name, start_date, end_date, status, closed_at
        "#,
    )
    .bind(user.company_id)
    .bind(req.name.trim())
    .bind(req.start_date)
    .bind(req.end_date)
    .fetch_one(&st.db)
    .await?;
    audit::record(
        &st.db,
        &user,
        "create",
        "accounting_period",
        Some(row.id),
        serde_json::json!({ "name": row.name, "start_date": row.start_date, "end_date": row.end_date }),
    )
    .await;
    Ok(Json(row))
}

async fn close_period(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> Result<Json<AccountingPeriod>, AppError> {
    user.require_admin()?;
    let mut tx = st.db.begin().await?;

    let period = sqlx::query_as::<_, AccountingPeriod>(
        r#"
        SELECT id, company_id, name, start_date, end_date, status, closed_at
        FROM accounting_periods
        WHERE id = $1 AND company_id = $2 AND status = 'open'
        FOR UPDATE
        "#,
    )
    .bind(id)
    .bind(user.company_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        AppError::BadRequest("Period not found, not in this company, or already closed".into())
    })?;

    let draft_count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM journal_entries
        WHERE company_id = $1
          AND status = 'draft'
          AND deleted_at IS NULL
          AND entry_date BETWEEN $2 AND $3
        "#,
    )
    .bind(user.company_id)
    .bind(period.start_date)
    .bind(period.end_date)
    .fetch_one(&mut *tx)
    .await?;
    if draft_count > 0 {
        return Err(AppError::BadRequest(format!(
            "Cannot close period: {draft_count} draft journal entry/entries remain in this period. Post or delete them first."
        )));
    }

    let row = sqlx::query_as::<_, AccountingPeriod>(
        r#"
        UPDATE accounting_periods
        SET status = 'closed', closed_at = now(), closed_by = $3
        WHERE id = $1 AND company_id = $2 AND status = 'open'
        RETURNING id, company_id, name, start_date, end_date, status, closed_at
        "#,
    )
    .bind(id)
    .bind(user.company_id)
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    audit::record(
        &st.db,
        &user,
        "close",
        "accounting_period",
        Some(row.id),
        serde_json::json!({ "name": row.name, "start_date": row.start_date, "end_date": row.end_date }),
    )
    .await;
    Ok(Json(row))
}
