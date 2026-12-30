use crate::ui::{auth::login, shared::*};
use chrono::NaiveDate;
use serde::Deserialize;
use sqlx::{FromRow, PgPool};
use topcoat::{
    Result,
    context::{Cx, context},
    router::{
        content::Form,
        error::{SeeOther, see_other},
        href, page, route,
    },
    view::{View, view},
};
use uuid::Uuid;

#[derive(FromRow)]
struct PeriodView {
    id: Uuid,
    name: String,
    start_date: NaiveDate,
    end_date: NaiveDate,
    status: String,
    closed_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Deserialize)]
struct PeriodCreateForm {
    name: String,
    start_date: NaiveDate,
    end_date: NaiveDate,
}

#[page("/periods")]
pub(crate) async fn periods_page(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let user = current_user(cx).await?;
    let periods = match &user {
        Some(user) => {
            sqlx::query_as::<_, PeriodView>(
                r#"
                SELECT id, name, start_date, end_date, status, closed_at
                FROM accounting_periods
                WHERE company_id = $1
                ORDER BY start_date DESC
                "#,
            )
            .bind(user.company_id)
            .fetch_all(pool)
            .await?
        }
        None => Vec::new(),
    };
    let can_write = user.as_ref().map(|u| u.role != "viewer").unwrap_or(false);
    let is_admin = user.as_ref().map(|u| u.role == "admin").unwrap_or(false);

    Ok(view! {
        <div class="page-heading">
            <div>
                <p class="eyebrow">"Close book"</p>
                <h1>"Accounting Periods"</h1>
                <p class="subheading">"Organize your books into periods and lock completed ones against changes."</p>
            </div>
        </div>

        if user.is_some() {
            <section class="panel" style="margin-bottom:18px;">
                <div class="panel-heading">
                    <div><p class="eyebrow">"Periods"</p><h2 class="panel-title">"Fiscal calendar"</h2></div>
                </div>
                if periods.is_empty() {
                    <div class="empty-state">
                        <strong>"No periods yet"</strong>
                        "Create a period to start tracking and closing your books."
                    </div>
                } else {
                    <div class="table-wrap">
                        <table>
                            <thead><tr><th>"Name"</th><th>"Start"</th><th>"End"</th><th>"Status"</th><th>"Closed at"</th><th>"Actions"</th></tr></thead>
                            <tbody>
                                for period in &periods {
                                    <tr>
                                        <td class="primary-cell">(period.name.clone())</td>
                                        <td>(period.start_date.to_string())</td>
                                        <td>(period.end_date.to_string())</td>
                                        <td><span class=(format!("status {}", period.status))>(period.status.clone())</span></td>
                                        <td>(period.closed_at.map(|d| d.to_rfc3339()).unwrap_or_default())</td>
                                        <td>
                                            if period.status == "open" && is_admin {
                                                <form method="POST" action=(href!(period_close))>
                                                    <input type="hidden" name="id" value=(period.id.to_string())>
                                                    <button class="button button-secondary danger-link" type="submit">"Close period"</button>
                                                </form>
                                            }
                                        </td>
                                    </tr>
                                }
                            </tbody>
                        </table>
                    </div>
                }
            </section>

            if can_write {
                <section class="panel">
                    <div class="panel-heading"><div><p class="eyebrow">"Setup"</p><h2 class="panel-title">"Create an accounting period"</h2></div></div>
                    <form method="POST" action=(href!(period_create)) class="form-grid" style="padding:20px 22px;">
                        <label>"Name"<input name="name" required="true" placeholder="e.g. 2026 Q1"></label>
                        <label>"Start date"<input type="date" name="start_date" required="true"></label>
                        <label>"End date"<input type="date" name="end_date" required="true"></label>
                        <button class="button" type="submit">"Create period"</button>
                    </form>
                </section>
            }
        } else {
            <section class="panel empty-state"><strong>"Select a company workspace"</strong><p><a class="button" href="/login">"Sign in"</a></p></section>
        }
    })
}
#[route(POST "/periods/create")]
pub(crate) async fn period_create(cx: &Cx, Form(form): Form<PeriodCreateForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" {
        bail!("Read-only users cannot perform this action");
    }
    if form.name.trim().is_empty() {
        bail!("Period name is required");
    }
    if form.start_date > form.end_date {
        bail!("Start date must be before end date");
    }
    let pool = context::<PgPool>(cx);
    sqlx::query(
        r#"
        INSERT INTO accounting_periods (company_id, name, start_date, end_date, status)
        VALUES ($1, $2, $3, $4, 'open')
        "#,
    )
    .bind(user.company_id)
    .bind(form.name.trim())
    .bind(form.start_date)
    .bind(form.end_date)
    .execute(pool)
    .await?;
    audit_record(
        pool,
        &user,
        "create",
        "accounting_period",
        None,
        serde_json::json!({ "name": form.name.trim(), "start_date": form.start_date, "end_date": form.end_date }),
    )
    .await;
    Ok(see_other(href!(periods_page).resolve(cx)))
}

#[route(POST "/periods/close")]
pub(crate) async fn period_close(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role != "admin" {
        bail!("Only admins can close accounting periods");
    }
    let pool = context::<PgPool>(cx);
    let mut tx = pool.begin().await?;
    let period = sqlx::query_as::<_, PeriodView>(
        r#"
        SELECT id, name, start_date, end_date, status, closed_at
        FROM accounting_periods
        WHERE id = $1 AND company_id = $2 AND status = 'open'
        FOR UPDATE
        "#,
    )
    .bind(form.id)
    .bind(user.company_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| topcoat::Error::msg("Period not found or already closed"))?;
    let drafts: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM journal_entries
        WHERE company_id = $1 AND status = 'draft' AND deleted_at IS NULL
          AND entry_date BETWEEN $2 AND $3
        "#,
    )
    .bind(user.company_id)
    .bind(period.start_date)
    .bind(period.end_date)
    .fetch_one(&mut *tx)
    .await?;
    if drafts > 0 {
        bail!(
            "Cannot close period: draft journal entries still exist in this period. Post or delete them first."
        );
    }
    sqlx::query(
        r#"
        UPDATE accounting_periods
        SET status = 'closed', closed_at = now(), closed_by = $3
        WHERE id = $1 AND company_id = $2
        "#,
    )
    .bind(form.id)
    .bind(user.company_id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit_record(
        pool,
        &user,
        "close",
        "accounting_period",
        Some(form.id),
        serde_json::json!({ "name": period.name }),
    )
    .await;
    Ok(see_other(href!(periods_page).resolve(cx)))
}
