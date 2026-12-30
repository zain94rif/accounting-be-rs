use argon2::{
    password_hash::{PasswordHasher, SaltString},
    Argon2,
};
use axum::{
    extract::{Extension, Path, Query, State},
    routing::{get, post, put},
    Json, Router,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{app::AppState, audit, auth::AuthUser, error::AppError};

#[derive(Deserialize)]
struct ListUsersParams {
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Deserialize)]
struct InviteUserRequest {
    email: String,
    initial_password: String,
    role: String,
}

#[derive(Deserialize)]
struct ResetPasswordRequest {
    new_password: String,
}

#[derive(Deserialize)]
struct ChangeRoleRequest {
    role: String,
}

#[derive(Serialize, FromRow)]
struct ManagedUser {
    id: Uuid,
    email: String,
    role: String,
    is_active: bool,
    created_at: chrono::DateTime<chrono::Utc>,
    last_login_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_users).post(invite_user))
        .route("/{id}/reset-password", post(reset_password))
        .route("/{id}/role", put(change_role))
}

async fn list_users(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(params): Query<ListUsersParams>,
) -> Result<Json<Vec<ManagedUser>>, AppError> {
    user.require_admin()?;
    let limit = params.limit.unwrap_or(50);
    let offset = params.offset.unwrap_or(0);
    if !(1..=100).contains(&limit) || offset < 0 {
        return Err(AppError::BadRequest(
            "limit must be between 1 and 100 and offset cannot be negative".to_string(),
        ));
    }

    let users = sqlx::query_as::<_, ManagedUser>(
        r#"
        SELECT id, email, role, is_active, created_at, last_login_at
        FROM users
        WHERE company_id = $1
        ORDER BY lower(email), id
        LIMIT $2 OFFSET $3
        "#,
    )
    .bind(user.company_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(users))
}

async fn invite_user(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Json(request): Json<InviteUserRequest>,
) -> Result<Json<ManagedUser>, AppError> {
    user.require_admin()?;
    let email = normalize_email(&request.email)?;
    validate_password(&request.initial_password)?;
    validate_role(&request.role)?;
    let password_hash = hash_password(&request.initial_password)?;

    let managed_user = sqlx::query_as::<_, ManagedUser>(
        r#"
        INSERT INTO users (company_id, email, password_hash, role)
        VALUES ($1, $2, $3, $4)
        RETURNING id, email, role, is_active, created_at, last_login_at
        "#,
    )
    .bind(user.company_id)
    .bind(email)
    .bind(password_hash)
    .bind(request.role)
    .fetch_one(&state.db)
    .await?;
    audit::record(
        &state.db,
        &user,
        "invite",
        "user",
        Some(managed_user.id),
        serde_json::json!({ "email": managed_user.email, "role": managed_user.role }),
    )
    .await;
    Ok(Json(managed_user))
}

async fn reset_password(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(target_user_id): Path<Uuid>,
    Json(request): Json<ResetPasswordRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    user.require_admin()?;
    validate_password(&request.new_password)?;
    let password_hash = hash_password(&request.new_password)?;

    let mut transaction = state.db.begin().await?;
    let result = sqlx::query(
        r#"
        UPDATE users
        SET password_hash = $1, password_changed_at = now()
        WHERE id = $2 AND company_id = $3
        "#,
    )
    .bind(password_hash)
    .bind(target_user_id)
    .bind(user.company_id)
    .execute(&mut *transaction)
    .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    sqlx::query("DELETE FROM sessions WHERE user_id = $1")
        .bind(target_user_id)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;

    audit::record(
        &state.db,
        &user,
        "reset_password",
        "user",
        Some(target_user_id),
        serde_json::json!({ "sessions_revoked": true }),
    )
    .await;
    Ok(Json(serde_json::json!({
        "status": "password_reset",
        "user_id": target_user_id
    })))
}

async fn change_role(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(target_user_id): Path<Uuid>,
    Json(request): Json<ChangeRoleRequest>,
) -> Result<Json<ManagedUser>, AppError> {
    user.require_admin()?;
    validate_role(&request.role)?;

    let mut transaction = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(user.company_id.to_string())
        .execute(&mut *transaction)
        .await?;

    let target = sqlx::query_as::<_, (String, bool)>(
        "SELECT role, is_active FROM users WHERE id = $1 AND company_id = $2 FOR UPDATE",
    )
    .bind(target_user_id)
    .bind(user.company_id)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(AppError::NotFound)?;

    if target.0 == "admin" && target.1 && request.role != "admin" {
        let active_admins: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM users WHERE company_id = $1 AND role = 'admin' AND is_active",
        )
        .bind(user.company_id)
        .fetch_one(&mut *transaction)
        .await?;
        if active_admins <= 1 {
            return Err(AppError::BadRequest(
                "The company must retain at least one active admin".to_string(),
            ));
        }
    }

    let managed_user = sqlx::query_as::<_, ManagedUser>(
        r#"
        UPDATE users SET role = $1
        WHERE id = $2 AND company_id = $3
        RETURNING id, email, role, is_active, created_at, last_login_at
        "#,
    )
    .bind(request.role)
    .bind(target_user_id)
    .bind(user.company_id)
    .fetch_one(&mut *transaction)
    .await?;

    sqlx::query("DELETE FROM sessions WHERE user_id = $1")
        .bind(target_user_id)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;

    audit::record(
        &state.db,
        &user,
        "change_role",
        "user",
        Some(target_user_id),
        serde_json::json!({ "from": target.0, "to": managed_user.role }),
    )
    .await;
    Ok(Json(managed_user))
}

fn normalize_email(email: &str) -> Result<String, AppError> {
    let email = email.trim().to_ascii_lowercase();
    let Some((local, domain)) = email.split_once('@') else {
        return Err(AppError::BadRequest(
            "A valid email address is required".to_string(),
        ));
    };
    if !email.is_ascii()
        || email.len() > 254
        || local.is_empty()
        || domain.is_empty()
        || local.contains('@')
        || domain.contains('@')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains("..")
        || !domain.contains('.')
        || email.chars().any(char::is_whitespace)
    {
        return Err(AppError::BadRequest(
            "A valid email address is required".to_string(),
        ));
    }
    Ok(email)
}

fn validate_password(password: &str) -> Result<(), AppError> {
    if password.len() < 12 || password.len() > 1024 {
        return Err(AppError::BadRequest(
            "Password must be between 12 and 1024 bytes".to_string(),
        ));
    }
    Ok(())
}

fn validate_role(role: &str) -> Result<(), AppError> {
    if !matches!(role, "admin" | "accountant" | "viewer") {
        return Err(AppError::BadRequest(
            "Role must be admin, accountant, or viewer".to_string(),
        ));
    }
    Ok(())
}

fn hash_password(password: &str) -> Result<String, AppError> {
    let mut salt_bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut salt_bytes);
    let salt = SaltString::encode_b64(&salt_bytes)
        .map_err(|error| AppError::Internal(error.to_string()))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| AppError::Internal(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_email_case_and_whitespace() {
        assert_eq!(
            normalize_email("  Bookkeeper@Example.com ").unwrap(),
            "bookkeeper@example.com"
        );
    }

    #[test]
    fn rejects_invalid_email_and_roles() {
        assert!(normalize_email("not-an-email").is_err());
        assert!(validate_role("owner").is_err());
        assert!(validate_role("accountant").is_ok());
    }

    #[test]
    fn enforces_initial_and_reset_password_length() {
        assert!(validate_password("short").is_err());
        assert!(validate_password("long-enough-password").is_ok());
    }
}
