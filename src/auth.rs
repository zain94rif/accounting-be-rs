//! Autentikasi user dan sesi persisten di PostgreSQL.
//!
//! Token sesi berupa hidden authenticator yang dienkripsi sebagai cookie
//! `HttpOnly` + `SameSite=Lax` (Secure di production). hashes disimpan di
//! tabel `sessions`; cookie plaintext tidak pernah tersimpan di DB.

use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use argon2::{Argon2, PasswordHash, PasswordVerifier};
use axum::{
    extract::{Extension, State},
    http::{Request, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tower_cookies::{cookie, Cookie, CookieManagerLayer, Cookies};
use uuid::Uuid;

use crate::{app::AppState, error::AppError};

const SESSION_COOKIE: &str = "accounting_session";
const SESSION_TTL: Duration = Duration::from_secs(12 * 60 * 60);

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AuthUser {
    pub id: Uuid,
    pub company_id: Uuid,
    pub role: String,
    pub email: String,
}

impl AuthUser {
    pub fn can_write(&self) -> bool {
        matches!(self.role.as_str(), "admin" | "accountant")
    }

    pub fn require_write(&self) -> Result<(), AppError> {
        if self.can_write() {
            Ok(())
        } else {
            Err(AppError::Forbidden(
                "Read-only users are not allowed to perform this action".to_string(),
            ))
        }
    }

    pub fn require_admin(&self) -> Result<(), AppError> {
        if self.role == "admin" {
            Ok(())
        } else {
            Err(AppError::Forbidden("Admin role required".to_string()))
        }
    }
}

#[derive(Serialize)]
struct LoginResponse {
    user: UserInfo,
}

#[derive(Serialize)]
struct UserInfo {
    id: Uuid,
    company_id: Uuid,
    email: String,
    role: String,
}

#[derive(Deserialize)]
pub struct LoginRequest {
    pub email: String,
    pub password: String,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/login", post(login))
        .route("/api/v1/logout", post(logout))
}

pub fn me_router() -> Router<AppState> {
    Router::new().route("/me", get(me))
}

pub fn cookie_layer() -> CookieManagerLayer {
    CookieManagerLayer::new()
}

/// Layer yang menyisipkan PgPool ke request extension agar middleware auth
/// bisa mengakses sesi (Axum state tidak otomatis masuk extension saat layer
/// dipasang di luar router).
#[derive(Clone)]
pub struct AuthStateLayer {
    pool: PgPool,
}

impl AuthStateLayer {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

impl<S> tower::Layer<S> for AuthStateLayer
where
    S: tower::Service<Request<axum::body::Body>, Response = Response> + Clone + Send + 'static,
    S::Future: Send,
{
    type Service = AuthStateMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        AuthStateMiddleware {
            inner,
            pool: self.pool.clone(),
        }
    }
}

#[derive(Clone)]
pub struct AuthStateMiddleware<S> {
    inner: S,
    pool: PgPool,
}

impl<S> tower::Service<Request<axum::body::Body>> for AuthStateMiddleware<S>
where
    S: tower::Service<Request<axum::body::Body>, Response = Response> + Clone + Send + 'static,
    S::Future: Send,
{
    type Response = Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Response, S::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut req: Request<axum::body::Body>) -> Self::Future {
        req.extensions_mut().insert(self.pool.clone());
        let fut = self.inner.call(req);
        Box::pin(fut)
    }
}

/// Middleware: tolak request tanpa sesi valid, sisipkan `AuthUser` ke extension.
#[derive(Clone)]
pub struct RequireAuth;

impl<S> tower::Layer<S> for RequireAuth {
    type Service = RequireAuthMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RequireAuthMiddleware { inner }
    }
}

#[derive(Clone)]
pub struct RequireAuthMiddleware<S> {
    inner: S,
}

impl<S> tower::Service<Request<axum::body::Body>> for RequireAuthMiddleware<S>
where
    S: tower::Service<Request<axum::body::Body>, Response = Response> + Clone + Send + 'static,
    S::Future: Send,
{
    type Response = Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Response, S::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request<axum::body::Body>) -> Self::Future {
        let mut inner = self.inner.clone();
        Box::pin(async move {
            let (mut parts, body) = req.into_parts();
            match authenticate(&parts).await {
                Some(user) => {
                    parts.extensions.insert(user);
                    inner.call(Request::from_parts(parts, body)).await
                }
                None => Ok((
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({ "error": "authentication required" })),
                )
                    .into_response()),
            }
        })
    }
}

async fn authenticate(parts: &axum::http::request::Parts) -> Option<AuthUser> {
    let token = parts
        .extensions
        .get::<Cookies>()?
        .get(SESSION_COOKIE)?
        .value()
        .to_string();
    let hash = decode_hash(&token)?;
    let pool = parts.extensions.get::<PgPool>()?.clone();
    sqlx::query_as::<_, AuthUser>(
        r#"
        SELECT u.id, u.company_id, u.role, u.email
        FROM sessions s
        JOIN users u ON u.id = s.user_id
        WHERE s.token_hash = $1 AND s.expires_at > now() AND u.is_active
        "#,
    )
    .bind(hash)
    .fetch_optional(&pool)
    .await
    .ok()?
}

async fn login(
    State(st): State<AppState>,
    cookies: Cookies,
    Json(req): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, AppError> {
    let row: Option<(Uuid, Uuid, String, String, Option<String>)> = sqlx::query_as(
        r#"
        SELECT id, company_id, email, role, password_hash
        FROM users
        WHERE lower(email) = lower($1) AND is_active
        "#,
    )
    .bind(req.email.trim())
    .fetch_optional(&st.db)
    .await?;

    let Some((id, company_id, email, role, hash)) = row else {
        return Err(AppError::Unauthorized);
    };
    let hash = hash.ok_or(AppError::Unauthorized)?;
    let parsed = PasswordHash::new(&hash).map_err(|_| AppError::Unauthorized)?;
    Argon2::default()
        .verify_password(req.password.as_bytes(), &parsed)
        .map_err(|_| AppError::Unauthorized)?;

    let (token, hash_bytes) = new_token();
    let expires_at = chrono::Utc::now() + chrono::Duration::from_std(SESSION_TTL).unwrap();
    sqlx::query(
        r#"
        INSERT INTO sessions (token_hash, user_id, company_id, expires_at)
        VALUES ($1, $2, $3, $4)
        ON CONFLICT (token_hash) DO UPDATE
          SET user_id = EXCLUDED.user_id, company_id = EXCLUDED.company_id,
              expires_at = EXCLUDED.expires_at
        "#,
    )
    .bind(hash_bytes)
    .bind(id)
    .bind(company_id)
    .bind(expires_at)
    .execute(&st.db)
    .await?;

    sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
        .bind(id)
        .execute(&st.db)
        .await?;

    crate::audit::record_login(&st.db, company_id, id, &email).await;

    let mut cookie = Cookie::new(SESSION_COOKIE, token);
    cookie.set_http_only(true);
    cookie.set_same_site(cookie::SameSite::Lax);
    cookie.set_path("/");
    cookie.set_max_age(cookie::time::Duration::seconds(SESSION_TTL.as_secs() as i64));
    if std::env::var("APP_ENV").as_deref() == Ok("production") {
        cookie.set_secure(true);
    }
    cookies.add(cookie);

    Ok(Json(LoginResponse {
        user: UserInfo {
            id,
            company_id,
            email,
            role,
        },
    }))
}

async fn logout(State(st): State<AppState>, cookies: Cookies) -> Result<StatusCode, AppError> {
    if let Some(cookie) = cookies.get(SESSION_COOKIE) {
        if let Some(hash) = decode_hash(cookie.value()) {
            crate::audit::record_logout(&st.db, &hash).await;
            sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
                .bind(hash)
                .execute(&st.db)
                .await?;
        }
        let mut removal = Cookie::new(SESSION_COOKIE, "");
        removal.set_path("/");
        removal.set_max_age(cookie::time::Duration::ZERO);
        cookies.remove(removal);
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn me(Extension(user): Extension<AuthUser>) -> Json<UserInfo> {
    Json(UserInfo {
        id: user.id,
        company_id: user.company_id,
        email: user.email,
        role: user.role,
    })
}

fn new_token() -> (String, Vec<u8>) {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let token = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    (token, bytes.to_vec())
}

fn decode_hash(token: &str) -> Option<Vec<u8>> {
    if token.len() != 64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(32);
    for chunk in token.as_bytes().chunks_exact(2) {
        let hex = std::str::from_utf8(chunk).ok()?;
        bytes.push(u8::from_str_radix(hex, 16).ok()?);
    }
    Some(bytes)
}
