use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Deserialize;
use sqlx::{FromRow, PgPool};
use topcoat::{
    Result,
    context::{Cx, context},
    cookie::Cookies as _,
    router::query_params,
};
use uuid::Uuid;

#[derive(FromRow)]
pub(crate) struct AccountRow {
    pub(crate) id: Uuid,
    pub(crate) code: String,
    pub(crate) name: String,
    pub(crate) account_type: String,
    pub(crate) normal_balance: String,
    pub(crate) is_active: bool,
}

#[derive(Clone, FromRow)]
pub(crate) struct AccountOptionRow {
    pub(crate) id: Uuid,
    pub(crate) code: String,
    pub(crate) name: String,
    pub(crate) account_type: String,
}

#[derive(FromRow)]
pub(crate) struct JournalRow {
    pub(crate) id: Uuid,
    pub(crate) entry_no: String,
    pub(crate) entry_date: NaiveDate,
    pub(crate) memo: Option<String>,
    pub(crate) status: String,
    pub(crate) entry_type: String,
}

#[derive(Deserialize)]
pub(crate) struct LoginForm {
    pub(crate) email: String,
    pub(crate) password: String,
}

#[derive(Deserialize)]
pub(crate) struct AccountCreateForm {
    pub(crate) code: String,
    pub(crate) name: String,
    pub(crate) account_type: String,
    pub(crate) normal_balance: String,
}

#[derive(Deserialize)]
pub(crate) struct AccountUpdateForm {
    pub(crate) id: Uuid,
    pub(crate) code: String,
    pub(crate) name: String,
    pub(crate) account_type: String,
    pub(crate) normal_balance: String,
    pub(crate) is_active: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct RecordIdForm {
    pub(crate) id: Uuid,
}

#[derive(Deserialize)]
pub(crate) struct CashFlowForm {
    pub(crate) id: Option<Uuid>,
    pub(crate) entry_no: Option<String>,
    pub(crate) entry_date: NaiveDate,
    pub(crate) reference: Option<String>,
    pub(crate) memo: Option<String>,
    pub(crate) direction: String,
    pub(crate) cash_account_id: Uuid,
    pub(crate) counterpart_account_id: Uuid,
    pub(crate) amount: Decimal,
}

#[derive(FromRow)]
pub(crate) struct CashFlowRow {
    pub(crate) id: Uuid,
    pub(crate) entry_no: String,
    pub(crate) entry_date: NaiveDate,
    pub(crate) reference: Option<String>,
    pub(crate) memo: Option<String>,
    pub(crate) status: String,
    pub(crate) direction: String,
    pub(crate) amount: Decimal,
    pub(crate) cash_account_id: Uuid,
    pub(crate) counterpart_account_id: Uuid,
    pub(crate) cash_account_name: String,
    pub(crate) counterpart_account_name: String,
}

#[derive(FromRow)]
pub(crate) struct ManagedUserRow {
    pub(crate) id: Uuid,
    pub(crate) email: String,
    pub(crate) role: String,
    pub(crate) is_active: bool,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) last_login_at: Option<DateTime<Utc>>,
}

#[derive(FromRow)]
pub(crate) struct AuditLogRow {
    pub(crate) actor_email: String,
    pub(crate) action: String,
    pub(crate) entity_type: String,
    pub(crate) entity_id: Option<Uuid>,
    pub(crate) details: serde_json::Value,
    pub(crate) created_at: DateTime<Utc>,
}

#[derive(Deserialize)]
pub(crate) struct UserInviteForm {
    pub(crate) email: String,
    pub(crate) initial_password: String,
    pub(crate) role: String,
}

#[derive(Deserialize)]
pub(crate) struct UserRoleForm {
    pub(crate) id: Uuid,
    pub(crate) role: String,
}

#[derive(Deserialize)]
pub(crate) struct UserPasswordForm {
    pub(crate) id: Uuid,
    pub(crate) new_password: String,
}

#[derive(Deserialize)]
pub(crate) struct CompanyUpdateForm {
    pub(crate) name: String,
}

#[query_params(error = bad_request)]
pub(crate) struct AuditFilters {
    pub(crate) action: Option<String>,
    pub(crate) entity_type: Option<String>,
    pub(crate) from: Option<NaiveDate>,
    pub(crate) to: Option<NaiveDate>,
}

pub(crate) const SESSION_COOKIE: &str = "accounting_session";
pub(crate) const SESSION_TTL: Duration = Duration::from_secs(12 * 60 * 60);

#[derive(sqlx::FromRow)]
pub(crate) struct CurrentUser {
    pub(crate) id: Uuid,
    pub(crate) company_id: Uuid,
    pub(crate) role: String,
    pub(crate) email: String,
}

pub(crate) async fn audit_record(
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

pub(crate) async fn audit_record_actor(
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

pub(crate) fn session_cookie(cx: &Cx) -> Option<String> {
    topcoat::cookie::cookies(cx)
        .get(SESSION_COOKIE)
        .map(|cookie| cookie.value().to_string())
}

pub(crate) fn decode_hash(token: &str) -> Option<Vec<u8>> {
    if token.len() != 64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(32);
    for chunk in token.as_bytes().chunks_exact(2) {
        bytes.push(u8::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()?);
    }
    Some(bytes)
}

pub(crate) async fn current_user(cx: &Cx) -> Result<Option<CurrentUser>> {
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

pub(crate) async fn current_company(cx: &Cx) -> Result<Option<Uuid>> {
    Ok(current_user(cx).await?.map(|user| user.company_id))
}
