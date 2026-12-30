//! Audit trail helper.
//!
//! Every business mutation records who acted, on which entity, and when.
//! Entries are append-only at the database level (see migration 0012).
//! Secrets (passwords, password hashes, session tokens) are never logged.

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::auth::AuthUser;

#[derive(Debug, FromRow, Serialize)]
pub struct AuditLogEntry {
    pub id: Uuid,
    pub company_id: Uuid,
    pub actor_id: Option<Uuid>,
    pub actor_email: String,
    pub action: String,
    pub entity_type: String,
    pub entity_id: Option<Uuid>,
    pub details: Value,
    pub created_at: DateTime<Utc>,
}

/// Best-effort audit write: a logging failure is reported in logs but does not
/// turn an already-committed business mutation into an HTTP error.
pub async fn record(
    db: &PgPool,
    actor: &AuthUser,
    action: &str,
    entity_type: &str,
    entity_id: Option<Uuid>,
    details: Value,
) {
    let result = sqlx::query(
        r#"
        INSERT INTO audit_logs
          (company_id, actor_id, actor_email, action, entity_type, entity_id, details)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        "#,
    )
    .bind(actor.company_id)
    .bind(actor.id)
    .bind(&actor.email)
    .bind(action)
    .bind(entity_type)
    .bind(entity_id)
    .bind(details)
    .execute(db)
    .await;
    if let Err(err) = result {
        tracing::warn!(%err, action, entity_type, "failed to write audit log");
    }
}

/// Login occurs before an `AuthUser` extension exists, so actor details are
/// passed explicitly.
pub async fn record_login(db: &PgPool, company_id: Uuid, actor_id: Uuid, email: &str) {
    let result = sqlx::query(
        r#"
        INSERT INTO audit_logs
          (company_id, actor_id, actor_email, action, entity_type, entity_id, details)
        VALUES ($1, $2, $3, 'login', 'user', $2, '{}'::jsonb)
        "#,
    )
    .bind(company_id)
    .bind(actor_id)
    .bind(email)
    .execute(db)
    .await;
    if let Err(err) = result {
        tracing::warn!(%err, "failed to write login audit log");
    }
}

/// Logout revokes a session by its hash; resolve the actor before deletion.
pub async fn record_logout(db: &PgPool, token_hash: &[u8]) {
    let actor: Option<(Uuid, Uuid, String)> = sqlx::query_as(
        r#"
        SELECT u.company_id, u.id, u.email
        FROM sessions s
        JOIN users u ON u.id = s.user_id
        WHERE s.token_hash = $1
        "#,
    )
    .bind(token_hash)
    .fetch_optional(db)
    .await
    .unwrap_or(None);
    if let Some((company_id, actor_id, email)) = actor {
        let result = sqlx::query(
            r#"
            INSERT INTO audit_logs
              (company_id, actor_id, actor_email, action, entity_type, entity_id, details)
            VALUES ($1, $2, $3, 'logout', 'session', NULL, '{}'::jsonb)
            "#,
        )
        .bind(company_id)
        .bind(actor_id)
        .bind(email)
        .execute(db)
        .await;
        if let Err(err) = result {
            tracing::warn!(%err, "failed to write logout audit log");
        }
    }
}
