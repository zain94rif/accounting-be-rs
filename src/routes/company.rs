use axum::{
    extract::{Extension, State},
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{app::AppState, audit, auth::AuthUser, error::AppError};

#[derive(Serialize, FromRow)]
struct CompanyProfile {
    id: Uuid,
    name: String,
}

#[derive(Deserialize)]
struct UpdateCompanyRequest {
    name: String,
}

pub fn router() -> Router<AppState> {
    Router::new().route("/", get(get_company).put(update_company))
}

async fn get_company(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
) -> Result<Json<CompanyProfile>, AppError> {
    let company =
        sqlx::query_as::<_, CompanyProfile>("SELECT id, name FROM companies WHERE id = $1")
            .bind(user.company_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or(AppError::NotFound)?;
    Ok(Json(company))
}

async fn update_company(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Json(request): Json<UpdateCompanyRequest>,
) -> Result<Json<CompanyProfile>, AppError> {
    user.require_admin()?;
    let name = request.name.trim();
    if name.is_empty() || name.len() > 160 {
        return Err(AppError::BadRequest(
            "Company name must be between 1 and 160 bytes".to_string(),
        ));
    }

    let company = sqlx::query_as::<_, CompanyProfile>(
        "UPDATE companies SET name = $1 WHERE id = $2 RETURNING id, name",
    )
    .bind(name)
    .bind(user.company_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(AppError::NotFound)?;
    audit::record(
        &state.db,
        &user,
        "update",
        "company",
        Some(company.id),
        serde_json::json!({ "name": company.name }),
    )
    .await;
    Ok(Json(company))
}
