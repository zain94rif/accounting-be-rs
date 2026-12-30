use axum::{
    extract::{Extension, Path, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    app::AppState,
    audit,
    auth::AuthUser,
    error::AppError,
    models::account::{Account, UpdateAccountReq},
};

#[derive(Deserialize)]
pub struct PaginationParams {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Deserialize)]
pub struct CreateAccountReq {
    pub code: String,
    pub name: String,
    pub account_type: String,
    pub normal_balance: String,
    pub parent_id: Option<Uuid>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", post(create_account).get(list_accounts))
        .route(
            "/{id}",
            get(get_account).put(update_account).delete(delete_account),
        )
}

async fn create_account(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Json(req): Json<CreateAccountReq>,
) -> Result<Json<Account>, AppError> {
    user.require_write()?;
    validate_account_fields(&req.code, &req.name, &req.account_type, &req.normal_balance)?;
    validate_parent_account(&st.db, user.company_id, req.parent_id, None).await?;

    let rec = sqlx::query_as::<_, Account>(
        r#"
        INSERT INTO accounts (company_id, code, name, account_type, normal_balance, parent_id)
        VALUES ($1,$2,$3,$4,$5,$6)
        RETURNING id, company_id, code, name, account_type, normal_balance, is_active, parent_id
        "#,
    )
    .bind(user.company_id)
    .bind(req.code)
    .bind(req.name)
    .bind(req.account_type)
    .bind(req.normal_balance)
    .bind(req.parent_id)
    .fetch_one(&st.db)
    .await?;

    audit::record(
        &st.db,
        &user,
        "create",
        "account",
        Some(rec.id),
        serde_json::json!({ "code": rec.code, "name": rec.name, "account_type": rec.account_type }),
    )
    .await;
    Ok(Json(rec))
}

async fn list_accounts(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    axum::extract::Query(params): axum::extract::Query<PaginationParams>,
) -> Result<Json<Vec<Account>>, AppError> {
    let (limit, offset) = pagination(params)?;

    let rows = sqlx::query_as::<_, Account>(
        r#"
        SELECT id, company_id, code, name, account_type, normal_balance, is_active, parent_id
        FROM accounts
        WHERE company_id = $1 AND deleted_at IS NULL
        ORDER BY code
        LIMIT $2 OFFSET $3
        "#,
    )
    .bind(user.company_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&st.db)
    .await?;

    Ok(Json(rows))
}

async fn get_account(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> Result<Json<Account>, AppError> {
    let row = sqlx::query_as::<_, Account>(
        r#"
        SELECT id, company_id, code, name, account_type, normal_balance, is_active, parent_id
        FROM accounts
        WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL
        "#,
    )
    .bind(id)
    .bind(user.company_id)
    .fetch_optional(&st.db)
    .await?;

    row.map(Json).ok_or(AppError::NotFound)
}

async fn update_account(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateAccountReq>,
) -> Result<Json<Account>, AppError> {
    user.require_write()?;
    validate_account_fields(&req.code, &req.name, &req.account_type, &req.normal_balance)?;

    let row = sqlx::query_as::<_, Account>(
        r#"
        UPDATE accounts
        SET code = $2, name = $3, account_type = $4, normal_balance = $5,
            is_active = $6, parent_id = $7
        WHERE id = $1 AND company_id = $8 AND deleted_at IS NULL
        RETURNING id, company_id, code, name, account_type, normal_balance, is_active, parent_id
        "#,
    )
    .bind(id)
    .bind(req.code)
    .bind(req.name)
    .bind(req.account_type)
    .bind(req.normal_balance)
    .bind(req.is_active)
    .bind(req.parent_id)
    .bind(user.company_id)
    .fetch_optional(&st.db)
    .await?
    .ok_or(AppError::NotFound)?;
    validate_parent_account(&st.db, user.company_id, req.parent_id, Some(id)).await?;

    audit::record(
        &st.db,
        &user,
        "update",
        "account",
        Some(row.id),
        serde_json::json!({ "code": row.code, "name": row.name, "is_active": row.is_active }),
    )
    .await;
    Ok(Json(row))
}

async fn delete_account(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    user.require_write()?;
    let exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM accounts WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL)",
    )
    .bind(id)
    .bind(user.company_id)
    .fetch_one(&st.db)
    .await?;

    if !exists {
        return Err(AppError::NotFound);
    }

    let used = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM journal_lines WHERE account_id = $1)",
    )
    .bind(id)
    .fetch_one(&st.db)
    .await?;

    if used {
        return Err(AppError::BadRequest(
            "Account is referenced by journal entries; deactivate it instead of deleting it."
                .to_string(),
        ));
    }

    sqlx::query("UPDATE accounts SET deleted_at = now(), is_active = false WHERE id = $1")
        .bind(id)
        .execute(&st.db)
        .await?;

    audit::record(
        &st.db,
        &user,
        "delete",
        "account",
        Some(id),
        serde_json::json!({}),
    )
    .await;
    Ok(Json(serde_json::json!({ "status": "deleted", "id": id })))
}

fn pagination(params: PaginationParams) -> Result<(i64, i64), AppError> {
    let limit = params.limit.unwrap_or(50);
    let offset = params.offset.unwrap_or(0);
    if !(1..=200).contains(&limit) || offset < 0 {
        return Err(AppError::BadRequest(
            "limit must be between 1 and 200 and offset cannot be negative".to_string(),
        ));
    }
    Ok((limit, offset))
}

fn validate_account_fields(
    code: &str,
    name: &str,
    account_type: &str,
    normal_balance: &str,
) -> Result<(), AppError> {
    if code.trim().is_empty() || name.trim().is_empty() {
        return Err(AppError::BadRequest(
            "Account code and name are required".to_string(),
        ));
    }
    if !matches!(
        account_type,
        "asset" | "liability" | "equity" | "revenue" | "expense"
    ) {
        return Err(AppError::BadRequest("Invalid account type".to_string()));
    }
    if !matches!(normal_balance, "debit" | "credit") {
        return Err(AppError::BadRequest("Invalid normal balance".to_string()));
    }
    Ok(())
}

async fn validate_parent_account(
    pool: &sqlx::PgPool,
    company_id: Uuid,
    parent_id: Option<Uuid>,
    account_id: Option<Uuid>,
) -> Result<(), AppError> {
    let Some(parent_id) = parent_id else {
        return Ok(());
    };
    if Some(parent_id) == account_id {
        return Err(AppError::BadRequest(
            "An account cannot be its own parent".to_string(),
        ));
    }
    let valid = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM accounts
            WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL
        )
        "#,
    )
    .bind(parent_id)
    .bind(company_id)
    .fetch_one(pool)
    .await?;
    if !valid {
        return Err(AppError::BadRequest(
            "Parent account must belong to the same company and be active".to_string(),
        ));
    }
    Ok(())
}
