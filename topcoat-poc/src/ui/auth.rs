use crate::ui::{dashboard::dashboard, shared::*};
use argon2::PasswordVerifier;
use sqlx::PgPool;
use topcoat::{
    Result,
    context::{Cx, context},
    cookie::Cookies as _,
    router::{
        content::Form,
        error::{SeeOther, see_other},
        href, page, route,
    },
    view::{View, view},
};
use uuid::Uuid;

#[page("/login")]
pub(crate) async fn login(cx: &Cx) -> Result<impl View> {
    let notice = if current_user(cx).await?.is_some() {
        "Signed in. Use the form to switch accounts."
    } else {
        "Sign in with your accounting user account."
    };
    Ok(view! {
        <div class="login-wrap">
            <section class="login-card">
                <span class="brand-mark">"L"</span>
                <p class="eyebrow">"Workspace"</p>
                <h1>"Sign in"</h1>
                <p class="subheading">"Open your company ledger."</p>
                <div class="notice">(notice)</div>
                <form method="POST" action=(href!(login_submit))>
                    <label>
                        "Email"
                        <input name="email" type="email" required="true" placeholder="you@company.com">
                    </label>
                    <label>
                        "Password"
                        <input name="password" type="password" required="true" placeholder="Password">
                    </label>
                    <button class="button" type="submit">"Sign in"</button>
                </form>
            </section>
        </div>
    })
}

#[route(POST "/login")]
pub(crate) async fn login_submit(cx: &Cx, Form(form): Form<LoginForm>) -> Result<SeeOther> {
    let pool = context::<PgPool>(cx);
    let row: Option<(Uuid, Uuid, String, Option<String>)> = sqlx::query_as(
        r#"
        SELECT id, company_id, email, password_hash
        FROM users
        WHERE lower(email) = lower($1) AND is_active
        "#,
    )
    .bind(form.email.trim())
    .fetch_optional(pool)
    .await?;

    let Some((user_id, company_id, email, stored_hash)) = row else {
        bail!("Invalid email or password");
    };
    let stored_hash =
        stored_hash.ok_or_else(|| topcoat::Error::msg("Invalid email or password"))?;
    let parsed = argon2::PasswordHash::new(&stored_hash)
        .map_err(|_| topcoat::Error::msg("Invalid stored password hash"))?;
    argon2::Argon2::default()
        .verify_password(form.password.as_bytes(), &parsed)
        .map_err(|_| topcoat::Error::msg("Invalid email or password"))?;

    let mut token_bytes = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut token_bytes);
    let token: String = token_bytes.iter().map(|b| format!("{b:02x}")).collect();
    let expires_at = chrono::Utc::now() + chrono::Duration::from_std(SESSION_TTL).unwrap();
    sqlx::query(
        r#"
        INSERT INTO sessions (token_hash, user_id, company_id, expires_at)
        VALUES ($1, $2, $3, $4)
        "#,
    )
    .bind(token_bytes.to_vec())
    .bind(user_id)
    .bind(company_id)
    .bind(expires_at)
    .execute(pool)
    .await?;
    sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
        .bind(user_id)
        .execute(pool)
        .await?;
    audit_record_actor(
        pool,
        company_id,
        Some(user_id),
        &email,
        "login",
        "user",
        Some(user_id),
        serde_json::json!({}),
    )
    .await;

    let mut cookie = topcoat::cookie::Cookie::new(SESSION_COOKIE, token);
    cookie.set_http_only(true);
    cookie.set_same_site(topcoat::cookie::SameSite::Lax);
    cookie.set_path("/");
    cookie.set_max_age(topcoat::cookie::time::Duration::seconds(
        SESSION_TTL.as_secs() as i64,
    ));
    if std::env::var("APP_ENV").as_deref() == Ok("production") {
        cookie.set_secure(true);
    }
    topcoat::cookie::cookies(cx).add(cookie);

    Ok(see_other(href!(dashboard).resolve(cx)))
}

#[route(POST "/logout")]
pub(crate) async fn logout(cx: &Cx) -> Result<SeeOther> {
    if let Some(token) = session_cookie(cx) {
        if let Some(hash) = decode_hash(&token) {
            let pool = context::<PgPool>(cx);
            let actor: Option<(Uuid, Uuid, String)> = sqlx::query_as(
                r#"
                SELECT u.company_id, u.id, u.email
                FROM sessions s JOIN users u ON u.id = s.user_id
                WHERE s.token_hash = $1
                "#,
            )
            .bind(hash.clone())
            .fetch_optional(pool)
            .await?;
            sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
                .bind(hash)
                .execute(pool)
                .await?;
            if let Some((company_id, actor_id, email)) = actor {
                audit_record_actor(
                    pool,
                    company_id,
                    Some(actor_id),
                    &email,
                    "logout",
                    "session",
                    None,
                    serde_json::json!({}),
                )
                .await;
            }
        }
    }
    let mut removal = topcoat::cookie::Cookie::new(SESSION_COOKIE, "");
    removal.set_path("/");
    removal.set_max_age(topcoat::cookie::time::Duration::ZERO);
    topcoat::cookie::cookies(cx).remove(removal);
    Ok(see_other(href!(login).resolve(cx)))
}

#[route(GET "/api/health")]
pub(crate) async fn health(cx: &Cx) -> Result<&'static str> {
    let pool = context::<PgPool>(cx);
    sqlx::query("SELECT 1").execute(pool).await?;
    Ok("ok")
}
