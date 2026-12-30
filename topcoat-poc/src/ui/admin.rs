use crate::ui::{auth::login, components::page_heading, shared::*};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, SaltString},
};
use rand::RngCore;
use sqlx::PgPool;
use topcoat::{
    Result,
    context::{Cx, context},
    router::{
        content::Form,
        error::{SeeOther, see_other},
        href, page, query_params, route,
    },
    view::{View, view},
};
use uuid::Uuid;

#[page("/users")]
pub(crate) async fn users_page(cx: &Cx) -> Result<impl View> {
    let user = current_user(cx).await?;
    let users = if let Some(user) = &user {
        if user.role == "admin" {
            sqlx::query_as::<_, ManagedUserRow>(
                r#"
                SELECT id, email, role, is_active, created_at, last_login_at
                FROM users
                WHERE company_id = $1
                ORDER BY lower(email), id
                LIMIT 100
                "#,
            )
            .bind(user.company_id)
            .fetch_all(context::<PgPool>(cx))
            .await?
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    Ok(view! {
        page_heading(eyebrow: "Administration", title: "Team & access", description: "Manage who can access this company ledger and what they can do.")
        if let Some(user) = &user {
            if user.role == "admin" {
                <section class="panel" style="margin-bottom:18px;">
                    <div class="panel-heading">
                        <div>
                            <h2 class="panel-title">"Invite a teammate"</h2>
                            <p class="panel-caption">"Create a company-scoped login. Share the temporary password through a separate secure channel."</p>
                        </div>
                    </div>
                    <form method="POST" action=(href!(user_invite)) class="form-grid" style="padding:20px 22px;">
                        <label>"Email address"<input type="email" name="email" required="true" autocomplete="off" placeholder="person@company.com"></label>
                        <label>"Temporary password"<input type="password" name="initial_password" required="true" minlength="12" autocomplete="new-password" placeholder="At least 12 characters"></label>
                        <label>
                            "Role"
                            <select name="role">
                                <option value="accountant">"Accountant — manage transactions"</option>
                                <option value="viewer">"Viewer — read only"</option>
                                <option value="admin">"Admin — manage users and settings"</option>
                            </select>
                        </label>
                        <button class="button" type="submit">"Create user"</button>
                    </form>
                    <p class="field-hint" style="padding:0 22px 18px;">"The app does not send invitation email. Passwords are never displayed again or written to the audit trail."</p>
                </section>

                <section class="panel">
                    <div class="panel-heading">
                        <div>
                            <h2 class="panel-title">"Company users"</h2>
                            <p class="panel-caption">"Showing up to 100 users. Role changes and password resets end the user's active sessions."</p>
                        </div>
                        <span class="role-badge">(format!("{} users", users.len()))</span>
                    </div>
                    if users.is_empty() {
                        <div class="empty-state"><strong>"No users found"</strong>"Invite a teammate to get started."</div>
                    } else {
                        <div class="table-wrap">
                            <table>
                                <thead>
                                    <tr><th>"User"</th><th>"Role"</th><th>"Status"</th><th>"Created"</th><th>"Last sign in"</th><th>"Manage"</th></tr>
                                </thead>
                                <tbody>
                                    for managed_user in &users {
                                        <tr>
                                            <td class="primary-cell">(managed_user.email.clone())</td>
                                            <td><span class="role-badge">(managed_user.role.clone())</span></td>
                                            <td>
                                                if managed_user.is_active {
                                                    <span class="active-label">"Active"</span>
                                                } else {
                                                    <span class="inactive-label">"Disabled"</span>
                                                }
                                            </td>
                                            <td>(managed_user.created_at.format("%Y-%m-%d").to_string())</td>
                                            <td>(managed_user.last_login_at.map(|date| date.format("%Y-%m-%d %H:%M UTC").to_string()).unwrap_or_else(|| "Never".to_string()))</td>
                                            <td>
                                                <details>
                                                    <summary>"Change role / reset password"</summary>
                                                    <div class="action-stack" style="padding-top:10px;">
                                                        <form method="POST" action=(href!(user_change_role)) class="action-stack">
                                                            <input type="hidden" name="id" value=(managed_user.id.to_string())>
                                                            <select name="role">
                                                                for role in ["admin", "accountant", "viewer"] {
                                                                    if managed_user.role == role {
                                                                        <option value=(role) selected="selected">(role)</option>
                                                                    } else {
                                                                        <option value=(role)>(role)</option>
                                                                    }
                                                                }
                                                            </select>
                                                            <button class="button button-secondary" type="submit">"Save role"</button>
                                                        </form>
                                                        <form method="POST" action=(href!(user_reset_password)) class="action-stack">
                                                            <input type="hidden" name="id" value=(managed_user.id.to_string())>
                                                            <input type="password" name="new_password" minlength="12" required="true" autocomplete="new-password" placeholder="New password (12+ chars)">
                                                            <button class="button button-secondary" type="submit">"Reset password"</button>
                                                        </form>
                                                    </div>
                                                </details>
                                            </td>
                                        </tr>
                                    }
                                </tbody>
                            </table>
                        </div>
                    }
                </section>
            } else {
                <section class="panel empty-state"><strong>"Admin access required"</strong>"Only company admins can manage team members."</section>
            }
        } else {
            <section class="panel empty-state"><strong>"Sign in to continue"</strong><p><a class="button" href="/login">"Sign in"</a></p></section>
        }
    })
}

#[page("/company")]
pub(crate) async fn company_page(cx: &Cx) -> Result<impl View> {
    let user = current_user(cx).await?;
    let company = if let Some(user) = &user {
        sqlx::query_as::<_, (Uuid, String)>("SELECT id, name FROM companies WHERE id = $1")
            .bind(user.company_id)
            .fetch_optional(context::<PgPool>(cx))
            .await?
    } else {
        None
    };

    Ok(view! {
        <div class="page-heading">
            <div>
                <p class="eyebrow">"Administration"</p>
                <h1>"Company settings"</h1>
                <p class="subheading">"Review the company attached to your current secure session."</p>
            </div>
        </div>
        if let (Some(user), Some((company_id, name))) = (&user, &company) {
            <section class="panel" style="max-width:760px;">
                <div class="panel-heading">
                    <div><h2 class="panel-title">"Company profile"</h2><p class="panel-caption">"This workspace is selected by your login session."</p></div>
                </div>
                <div class="form-grid" style="padding:20px 22px;">
                    <div>
                        <p class="stat-label">"Company ID"</p>
                        <p class="primary-cell">(company_id.to_string())</p>
                    </div>
                    <div>
                        <p class="stat-label">"Your access"</p>
                        <p><span class="role-badge">(user.role.clone())</span></p>
                    </div>
                </div>
                if user.role == "admin" {
                    <form method="POST" action=(href!(company_update)) class="form-grid" style="padding:0 22px 22px;">
                        <label>"Company name"<input name="name" maxlength="160" required="true" value=(name.clone())></label>
                        <button class="button" type="submit">"Save company profile"</button>
                    </form>
                } else {
                    <div style="padding:0 22px 22px;"><p class="field-hint">"Only an admin can change company details."</p></div>
                }
            </section>
        } else {
            <section class="panel empty-state"><strong>"Sign in to continue"</strong><p><a class="button" href="/login">"Sign in"</a></p></section>
        }
    })
}

#[page("/audit-logs")]
pub(crate) async fn audit_logs_page(cx: &Cx) -> Result<impl View> {
    let user = current_user(cx).await?;
    let filters = query_params::<AuditFilters>(cx)?;
    let invalid_range = matches!((filters.from, filters.to), (Some(from), Some(to)) if from > to);
    let (from, to) = if invalid_range {
        (None, None)
    } else {
        (filters.from, filters.to)
    };
    let logs = if let Some(user) = &user {
        sqlx::query_as::<_, AuditLogRow>(
            r#"
            SELECT actor_email, action, entity_type, entity_id, details, created_at
            FROM audit_logs
            WHERE company_id = $1
              AND ($2::text IS NULL OR action = $2)
              AND ($3::text IS NULL OR entity_type = $3)
              AND ($4::date IS NULL OR created_at >= $4::timestamptz)
              AND ($5::date IS NULL OR created_at < ($5::date + 1))
            ORDER BY created_at DESC, id DESC
            LIMIT 100
            "#,
        )
        .bind(user.company_id)
        .bind(filters.action.as_deref().filter(|value| !value.is_empty()))
        .bind(
            filters
                .entity_type
                .as_deref()
                .filter(|value| !value.is_empty()),
        )
        .bind(from)
        .bind(to)
        .fetch_all(context::<PgPool>(cx))
        .await?
    } else {
        Vec::new()
    };

    Ok(view! {
        <div class="page-heading">
            <div>
                <p class="eyebrow">"Governance"</p>
                <h1>"Audit trail"</h1>
                <p class="subheading">"A read-only timeline of changes made in this company workspace."</p>
            </div>
        </div>
        if let Some(_user) = &user {
            if invalid_range {
                <div class="notice">"The start date must be on or before the end date. Date filters were ignored."</div>
            }
            <section class="panel">
                <form method="GET" action="/audit-logs" class="filter-bar">
                    <label>
                        "Action"
                        <select name="action">
                            <option value="">"All actions"</option>
                            for action in ["create", "update", "delete", "post", "reverse", "close", "invite", "change_role", "reset_password", "login", "logout"] {
                                if filters.action.as_deref() == Some(action) {
                                    <option value=(action) selected="selected">(action)</option>
                                } else {
                                    <option value=(action)>(action)</option>
                                }
                            }
                        </select>
                    </label>
                    <label>
                        "Record type"
                        <select name="entity_type">
                            <option value="">"All records"</option>
                            for entity_type in ["account", "journal_entry", "cash_flow", "accounting_period", "user", "company", "session"] {
                                if filters.entity_type.as_deref() == Some(entity_type) {
                                    <option value=(entity_type) selected="selected">(entity_type)</option>
                                } else {
                                    <option value=(entity_type)>(entity_type)</option>
                                }
                            }
                        </select>
                    </label>
                    <label>"From"<input type="date" name="from" value=(from.map(|date| date.to_string()).unwrap_or_default())></label>
                    <label>"To"<input type="date" name="to" value=(to.map(|date| date.to_string()).unwrap_or_default())></label>
                    <button class="button" type="submit">"Filter activity"</button>
                    <a class="button button-secondary" href="/audit-logs">"Clear"</a>
                </form>
                <div class="panel-heading">
                    <div><h2 class="panel-title">"Recent activity"</h2><p class="panel-caption">"Latest 100 matching events. Audit records are immutable."</p></div>
                    <span class="role-badge">(format!("{} events", logs.len()))</span>
                </div>
                if logs.is_empty() {
                    <div class="empty-state"><strong>"No matching activity"</strong>"Try changing the filters or check again after a change is made."</div>
                } else {
                    <div class="table-wrap">
                        <table>
                            <thead><tr><th>"When"</th><th>"Who"</th><th>"Action"</th><th>"Record"</th><th>"Details"</th></tr></thead>
                            <tbody>
                                for log in &logs {
                                    <tr>
                                        <td class="primary-cell">(log.created_at.format("%Y-%m-%d %H:%M:%S UTC").to_string())</td>
                                        <td>(log.actor_email.clone())</td>
                                        <td><span class="role-badge">(log.action.clone())</span></td>
                                        <td>
                                            <span class="primary-cell">(log.entity_type.clone())</span>
                                            if let Some(entity_id) = log.entity_id { <small class="stat-note">(entity_id.to_string())</small> }
                                        </td>
                                        <td class="detail-cell">(log.details.to_string())</td>
                                    </tr>
                                }
                            </tbody>
                        </table>
                    </div>
                }
            </section>
        } else {
            <section class="panel empty-state"><strong>"Sign in to continue"</strong><p><a class="button" href="/login">"Sign in"</a></p></section>
        }
    })
}
#[route(POST "/users/invite")]
pub(crate) async fn user_invite(cx: &Cx, Form(form): Form<UserInviteForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role != "admin" {
        bail!("Only admins can invite company users");
    }

    let email = form.email.trim().to_ascii_lowercase();
    if !valid_email(&email) {
        bail!("Enter a valid email address");
    }
    if form.initial_password.len() < 12 || form.initial_password.len() > 1024 {
        bail!("Password must be between 12 and 1024 bytes");
    }
    if !matches!(form.role.as_str(), "admin" | "accountant" | "viewer") {
        bail!("Select a valid role");
    }

    let mut salt_bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut salt_bytes);
    let salt = SaltString::encode_b64(&salt_bytes)
        .map_err(|error| topcoat::Error::msg(error.to_string()))?;
    let password_hash = Argon2::default()
        .hash_password(form.initial_password.as_bytes(), &salt)
        .map_err(|error| topcoat::Error::msg(error.to_string()))?
        .to_string();

    let pool = context::<PgPool>(cx);
    let target_id = sqlx::query_scalar::<_, Uuid>(
        r#"
        INSERT INTO users (company_id, email, password_hash, role)
        VALUES ($1, $2, $3, $4)
        RETURNING id
        "#,
    )
    .bind(user.company_id)
    .bind(&email)
    .bind(password_hash)
    .bind(&form.role)
    .fetch_one(pool)
    .await?;
    audit_record(
        pool,
        &user,
        "invite",
        "user",
        Some(target_id),
        serde_json::json!({ "email": email, "role": form.role }),
    )
    .await;
    Ok(see_other(href!(users_page).resolve(cx)))
}

#[route(POST "/users/change-role")]
pub(crate) async fn user_change_role(cx: &Cx, Form(form): Form<UserRoleForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role != "admin" {
        bail!("Only admins can change user roles");
    }
    if !matches!(form.role.as_str(), "admin" | "accountant" | "viewer") {
        bail!("Select a valid role");
    }

    let pool = context::<PgPool>(cx);
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(user.company_id.to_string())
        .execute(&mut *tx)
        .await?;
    let previous = sqlx::query_as::<_, (String, bool)>(
        "SELECT role, is_active FROM users WHERE id = $1 AND company_id = $2 FOR UPDATE",
    )
    .bind(form.id)
    .bind(user.company_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| topcoat::Error::msg("User not found in this company"))?;
    if previous.0 == "admin" && previous.1 && form.role != "admin" {
        let admin_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM users WHERE company_id = $1 AND role = 'admin' AND is_active",
        )
        .bind(user.company_id)
        .fetch_one(&mut *tx)
        .await?;
        if admin_count <= 1 {
            bail!("The company must retain at least one active admin");
        }
    }
    sqlx::query("UPDATE users SET role = $1 WHERE id = $2 AND company_id = $3")
        .bind(&form.role)
        .bind(form.id)
        .bind(user.company_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM sessions WHERE user_id = $1")
        .bind(form.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    audit_record(
        pool,
        &user,
        "change_role",
        "user",
        Some(form.id),
        serde_json::json!({ "from": previous.0, "to": form.role }),
    )
    .await;
    Ok(see_other(href!(users_page).resolve(cx)))
}

#[route(POST "/users/reset-password")]
pub(crate) async fn user_reset_password(
    cx: &Cx,
    Form(form): Form<UserPasswordForm>,
) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role != "admin" {
        bail!("Only admins can reset user passwords");
    }
    if form.new_password.len() < 12 || form.new_password.len() > 1024 {
        bail!("Password must be between 12 and 1024 bytes");
    }

    let mut salt_bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut salt_bytes);
    let salt = SaltString::encode_b64(&salt_bytes)
        .map_err(|error| topcoat::Error::msg(error.to_string()))?;
    let password_hash = Argon2::default()
        .hash_password(form.new_password.as_bytes(), &salt)
        .map_err(|error| topcoat::Error::msg(error.to_string()))?
        .to_string();

    let pool = context::<PgPool>(cx);
    let mut tx = pool.begin().await?;
    let result = sqlx::query(
        "UPDATE users SET password_hash = $1, password_changed_at = now() WHERE id = $2 AND company_id = $3",
    )
    .bind(password_hash)
    .bind(form.id)
    .bind(user.company_id)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        bail!("User not found in this company");
    }
    sqlx::query("DELETE FROM sessions WHERE user_id = $1")
        .bind(form.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    audit_record(
        pool,
        &user,
        "reset_password",
        "user",
        Some(form.id),
        serde_json::json!({ "sessions_revoked": true }),
    )
    .await;
    Ok(see_other(href!(users_page).resolve(cx)))
}

#[route(POST "/company/update")]
pub(crate) async fn company_update(
    cx: &Cx,
    Form(form): Form<CompanyUpdateForm>,
) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role != "admin" {
        bail!("Only admins can update company settings");
    }
    let name = form.name.trim();
    if name.is_empty() || name.len() > 160 {
        bail!("Company name must be between 1 and 160 bytes");
    }
    let pool = context::<PgPool>(cx);
    let result = sqlx::query("UPDATE companies SET name = $1 WHERE id = $2")
        .bind(name)
        .bind(user.company_id)
        .execute(pool)
        .await?;
    if result.rows_affected() == 0 {
        bail!("Company not found");
    }
    audit_record(
        pool,
        &user,
        "update",
        "company",
        Some(user.company_id),
        serde_json::json!({ "name": name }),
    )
    .await;
    Ok(see_other(href!(company_page).resolve(cx)))
}

fn valid_email(email: &str) -> bool {
    if !email.is_ascii() || email.len() > 254 || email.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !local.contains('@')
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
}
