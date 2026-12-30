use crate::ui::shared::*;
use sqlx::PgPool;
use topcoat::{
    Result,
    context::{Cx, context},
    router::page,
    view::{View, view},
};

#[page("/")]
pub(crate) async fn dashboard(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let company_id = current_company(cx).await?;
    let data = match company_id {
        Some(company_id) => {
            let account_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM accounts WHERE company_id = $1 AND deleted_at IS NULL",
            )
            .bind(company_id)
            .fetch_one(pool)
            .await?;

            let journal_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM journal_entries WHERE company_id = $1 AND deleted_at IS NULL",
            )
            .bind(company_id)
            .fetch_one(pool)
            .await?;

            let recent_journals = sqlx::query_as::<_, JournalRow>(
                r#"
                SELECT id, entry_no, entry_date, memo, status, entry_type
                FROM journal_entries
                WHERE company_id = $1 AND deleted_at IS NULL
                ORDER BY entry_date DESC, entry_no DESC
                LIMIT 5
                "#,
            )
            .bind(company_id)
            .fetch_all(pool)
            .await?;

            Some((account_count, journal_count, recent_journals))
        }
        None => None,
    };

    Ok(view! {
        <div class="page-heading">
            <div>
                <p class="eyebrow">"Overview"</p>
                <h1>"Good morning"</h1>
                <p class="subheading">"Here is what's happening with your books today."</p>
            </div>
            <a class="button" href="/journals">"View journal entries"</a>
        </div>
        if let Some((account_count, journal_count, recent_journals)) = data {
            <section class="stats-grid">
                <article class="stat-card">
                    <div>
                        <span class="stat-label">"Chart of accounts"</span>
                        <strong class="stat-value">(account_count)</strong>
                        <span class="stat-note">"Accounts in your ledger"</span>
                    </div>
                    <span class="stat-icon">"COA"</span>
                </article>
                <article class="stat-card">
                    <div>
                        <span class="stat-label">"Journal entries"</span>
                        <strong class="stat-value">(journal_count)</strong>
                        <span class="stat-note">"Draft and posted entries"</span>
                    </div>
                    <span class="stat-icon green">"JE"</span>
                </article>
            </section>
            <section class="panel">
                <div class="panel-heading">
                    <div>
                        <h2 class="panel-title">"Recent journal entries"</h2>
                        <p class="panel-caption">"Latest activity recorded in your books"</p>
                    </div>
                    <a class="text-link" href="/journals">"See all"</a>
                </div>
                if recent_journals.is_empty() {
                    <div class="empty-state">
                        <strong>"No journal entries yet"</strong>
                        "Journal activity will appear here once recorded."
                    </div>
                } else {
                    <div class="table-wrap">
                        <table>
                            <thead>
                                <tr><th>"Entry"</th><th>"Date"</th><th>"Description"</th><th>"Status"</th></tr>
                            </thead>
                            <tbody>
                                for journal in recent_journals {
                                    <tr>
                                        <td class="primary-cell">(journal.entry_no)</td>
                                        <td>(journal.entry_date.format("%Y-%m-%d").to_string())</td>
                                        <td>
                                            if let Some(memo) = journal.memo { (memo) } else { "-" }
                                        </td>
                                        <td>
                                            if journal.status == "posted" {
                                                <span class="status posted">(journal.status.clone())</span>
                                            } else {
                                                <span class="status draft">(journal.status.clone())</span>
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
                <strong>"Choose a company to get started"</strong>
                "Select a company workspace to view its accounting overview."
                <p><a class="button" href="/login">"Select company"</a></p>
            </section>
        }
    })
}
