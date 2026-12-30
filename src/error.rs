use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("db error: {0}")]
    Db(#[from] sqlx::Error),

    #[error("not found")]
    NotFound,

    #[error("bad request: {0}")]
    BadRequest(String),

    #[error("unauthorized")]
    Unauthorized,

    #[error("forbidden: {0}")]
    Forbidden(String),

    #[error("internal error: {0}")]
    Internal(String),
}

#[derive(Serialize)]
struct ErrBody {
    error: String,
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        match &self {
            AppError::Db(err) => {
                if let Some(db_err) = err.as_database_error() {
                    if db_err.code().as_deref() == Some("P0001") {
                        // RAISE EXCEPTION dari fungsi/trigger PL/pgSQL.
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(ErrBody {
                                error: db_err.message().to_string(),
                            }),
                        )
                            .into_response();
                    }
                    if db_err.code().as_deref() == Some("23505") {
                        let message = match db_err.constraint() {
                            Some("accounts_company_id_code_key") => {
                                "Kode akun sudah terdaftar untuk perusahaan ini."
                            }
                            Some("journal_entries_company_id_entry_no_key") => {
                                "Nomor jurnal sudah terdaftar untuk perusahaan ini."
                            }
                            Some("users_email_lower_unique") => {
                                "Email sudah terdaftar."
                            }
                            _ => "Data duplikat. Pastikan nilai unik.",
                        };
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(ErrBody {
                                error: message.to_string(),
                            }),
                        )
                            .into_response();
                    }
                    if matches!(db_err.code().as_deref(), Some("23514" | "23503" | "22P02")) {
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(ErrBody {
                                error: format!("Invalid data: {}", db_err.message()),
                            }),
                        )
                            .into_response();
                    }
                }
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(ErrBody {
                        error: self.to_string(),
                    }),
                )
                    .into_response()
            }
            AppError::NotFound => (
                StatusCode::NOT_FOUND,
                Json(ErrBody {
                    error: self.to_string(),
                }),
            )
                .into_response(),
            AppError::BadRequest(msg) => (
                StatusCode::BAD_REQUEST,
                Json(ErrBody { error: msg.clone() }),
            )
                .into_response(),
            AppError::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                Json(ErrBody {
                    error: "Authentication required".to_string(),
                }),
            )
                .into_response(),
            AppError::Forbidden(msg) => (
                StatusCode::FORBIDDEN,
                Json(ErrBody {
                    error: msg.to_string(),
                }),
            )
                .into_response(),
            AppError::Internal(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrBody {
                    error: "Internal server error".to_string(),
                }),
            )
                .into_response(),
        }
    }
}
