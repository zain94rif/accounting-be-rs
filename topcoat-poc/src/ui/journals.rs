use crate::ui::{auth::login, components::page_heading, shared::*};
use sqlx::PgPool;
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

#[page("/journals")]
pub(crate) async fn journals(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let company_id = current_company(cx).await?;
    let journals = match company_id {
        Some(company_id) => {
            sqlx::query_as::<_, JournalRow>(
                r#"
            SELECT id, entry_no, entry_date, memo, status, entry_type
            FROM journal_entries
            WHERE company_id = $1 AND deleted_at IS NULL
            ORDER BY entry_date DESC, entry_no DESC
            LIMIT 100
            "#,
            )
            .bind(company_id)
            .fetch_all(pool)
            .await?
        }
        None => Vec::new(),
    };

    Ok(view! {
        page_heading(eyebrow: "Transactions", title: "Journal Entries", description: "Review the entries recorded in your accounting ledger.")
        if company_id.is_some() {
            <section class="panel">
                <div class="panel-heading">
                    <div>
                        <h2 class="panel-title">"All entries"</h2>
                        <p class="panel-caption">"Most recent 100 entries"</p>
                    </div>
                    <span class="status posted">"Ledger"</span>
                </div>
                if journals.is_empty() {
                    <div class="empty-state">
                        <strong>"No journal entries found"</strong>
                        "New entries will be listed here once recorded."
                    </div>
                } else {
                    <div class="table-wrap">
                        <table>
                            <thead>
                                <tr>
                                    <th>"Entry no."</th>
                                    <th>"Date"</th>
                                    <th>"Description"</th>
                                    <th>"Type"</th>
                                    <th>"Status"</th>
                                    <th>"Actions"</th>
                                </tr>
                            </thead>
                            <tbody>
                                for journal in journals {
                                    <tr>
                                        <td class="primary-cell">(journal.entry_no)</td>
                                        <td>(journal.entry_date.format("%Y-%m-%d").to_string())</td>
                                        <td>
                                            if let Some(memo) = journal.memo {
                                                (memo)
                                            } else {
                                                "-"
                                            }
                                        </td>
                                        <td>(journal.entry_type.clone())</td>
                                        <td>
                                            if journal.status == "posted" {
                                                <span class="status posted">(journal.status.clone())</span>
                                            } else {
                                                <span class="status draft">(journal.status.clone())</span>
                                            }
                                        </td>
                                        <td>
                                            if journal.status == "draft" {
                                                <form method="POST" action=(href!(journal_post))>
                                                    <input type="hidden" name="id" value=(journal.id.to_string())>
                                                    <button class="button button-secondary" type="submit">"Post"</button>
                                                </form>
                                                <form method="POST" action=(href!(journal_delete))>
                                                    <input type="hidden" name="id" value=(journal.id.to_string())>
                                                    <button class="button button-secondary danger-link" type="submit">"Soft delete"</button>
                                                </form>
                                            } else if journal.status == "posted" && journal.entry_type != "reversal" {
                                                <form method="POST" action=(href!(journal_reverse))>
                                                    <input type="hidden" name="id" value=(journal.id.to_string())>
                                                    <button class="button button-secondary" type="submit">"Reverse"</button>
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
        } else {
            <section class="panel empty-state">
                <strong>"Select a company workspace"</strong>
                "Choose a company to view its journal entries."
                <p><a class="button" href="/login">"Select company"</a></p>
            </section>
        }
    })
}
#[route(POST "/journals/post")]
pub(crate) async fn journal_post(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" {
        bail!("Read-only users cannot perform this action");
    }
    let company_id = user.company_id;
    let pool = context::<PgPool>(cx);
    let mut tx = pool.begin().await?;
    let exists = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM journal_entries
            WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL
        )
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .fetch_one(&mut *tx)
    .await?;
    if !exists {
        bail!("Journal entry not found in current company");
    }

    sqlx::query("SELECT post_journal_entry($1)")
        .bind(form.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    audit_record(
        pool,
        &user,
        "post",
        "journal_entry",
        Some(form.id),
        serde_json::json!({}),
    )
    .await;
    Ok(see_other(href!(journals).resolve(cx)))
}

#[route(POST "/journals/delete")]
pub(crate) async fn journal_delete(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" {
        bail!("Read-only users cannot perform this action");
    }
    let company_id = user.company_id;
    let pool = context::<PgPool>(cx);
    let result = sqlx::query(
        r#"
        UPDATE journal_entries SET deleted_at = now()
        WHERE id = $1 AND company_id = $2 AND status = 'draft' AND deleted_at IS NULL
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        bail!("Only active draft entries in this company can be soft-deleted");
    }
    audit_record(
        pool,
        &user,
        "delete",
        "journal_entry",
        Some(form.id),
        serde_json::json!({}),
    )
    .await;
    Ok(see_other(href!(journals).resolve(cx)))
}

#[route(POST "/journals/reverse")]
pub(crate) async fn journal_reverse(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" {
        bail!("Read-only users cannot perform this action");
    }
    let company_id = user.company_id;
    let pool = context::<PgPool>(cx);
    let mut tx = pool.begin().await?;
    let source = sqlx::query_as::<_, JournalRow>(
        r#"
        SELECT id, entry_no, entry_date, memo, status, entry_type
        FROM journal_entries
        WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL AND status = 'posted'
        FOR UPDATE
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        topcoat::Error::msg("Only active posted entries in this company can be reversed")
    })?;

    let reversal_exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM journal_entries WHERE reversal_of_id = $1 AND deleted_at IS NULL)",
    )
    .bind(form.id)
    .fetch_one(&mut *tx)
    .await?;
    if reversal_exists {
        bail!("This journal entry has already been reversed");
    }

    let reversal_id = Uuid::new_v4();
    let reversal_no = format!("REV-{}-{}", source.entry_no, &reversal_id.to_string()[..8]);
    sqlx::query(
        r#"
        INSERT INTO journal_entries
            (id, company_id, entry_no, entry_date, memo, status, entry_type,
             reference, reversal_of_id, created_by)
        VALUES ($1, $2, $3, CURRENT_DATE, $4, 'draft', 'reversal', $5, $6, $7)
        "#,
    )
    .bind(reversal_id)
    .bind(company_id)
    .bind(reversal_no)
    .bind(format!("Reversal of {}", source.entry_no))
    .bind(source.entry_no)
    .bind(form.id)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r#"
        INSERT INTO journal_lines (journal_entry_id, account_id, description, debit, credit)
        SELECT $1, account_id, description, credit, debit
        FROM journal_lines WHERE journal_entry_id = $2
        "#,
    )
    .bind(reversal_id)
    .bind(form.id)
    .execute(&mut *tx)
    .await?;

    sqlx::query("SELECT post_journal_entry($1)")
        .bind(reversal_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    audit_record(
        pool,
        &user,
        "reverse",
        "journal_entry",
        Some(reversal_id),
        serde_json::json!({ "reversal_of": form.id }),
    )
    .await;
    Ok(see_other(href!(journals).resolve(cx)))
}
