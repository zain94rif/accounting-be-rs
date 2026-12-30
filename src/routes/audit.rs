use axum::{
    extract::{Extension, Query, State},
    routing::get,
    Json, Router,
};
use chrono::NaiveDate;
use serde::Deserialize;
use uuid::Uuid;

use crate::{app::AppState, audit::AuditLogEntry, auth::AuthUser, error::AppError};

#[derive(Deserialize)]
pub struct AuditLogQuery {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub action: Option<String>,
    pub entity_type: Option<String>,
    pub actor_id: Option<Uuid>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
}

pub fn router() -> Router<AppState> {
    Router::new().route("/", get(list_audit_logs))
}

/// Read-only, company-scoped audit trail. Available to every authenticated
/// role (viewers/auditors included); never accepts a `company_id` from client.
async fn list_audit_logs(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(q): Query<AuditLogQuery>,
) -> Result<Json<Vec<AuditLogEntry>>, AppError> {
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

    let rows = sqlx::query_as::<_, AuditLogEntry>(
        r#"
        SELECT id, company_id, actor_id, actor_email, action,
               entity_type, entity_id, details, created_at
        FROM audit_logs
        WHERE company_id = $1
          AND ($2::text IS NULL OR action = $2)
          AND ($3::text IS NULL OR entity_type = $3)
          AND ($4::uuid IS NULL OR actor_id = $4)
          AND ($5::date IS NULL OR created_at >= $5::timestamptz)
          AND ($6::date IS NULL OR created_at < ($6::date + 1))
        ORDER BY created_at DESC, id DESC
        LIMIT $7 OFFSET $8
        "#,
    )
    .bind(user.company_id)
    .bind(q.action)
    .bind(q.entity_type)
    .bind(q.actor_id)
    .bind(q.from)
    .bind(q.to)
    .bind(limit)
    .bind(offset)
    .fetch_all(&st.db)
    .await?;

    Ok(Json(rows))
}
