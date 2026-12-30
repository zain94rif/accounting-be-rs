use crate::ui::{auth::login, components::page_heading, shared::*};
use rust_decimal::Decimal;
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

#[page("/cash-flows")]
pub(crate) async fn cash_flows(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let company_id = current_company(cx).await?;
    let (account_options, flows) = match company_id {
        Some(company_id) => {
            let account_options = sqlx::query_as::<_, AccountOptionRow>(
                r#"
                SELECT id, code, name, account_type
                FROM accounts
                WHERE company_id = $1 AND deleted_at IS NULL AND is_active
                ORDER BY code
                "#,
            )
            .bind(company_id)
            .fetch_all(pool)
            .await?;

            let flows = sqlx::query_as::<_, CashFlowRow>(
                r#"
                SELECT e.id, e.entry_no, e.entry_date, e.reference, e.memo,
                       e.status, e.entry_type AS direction, e.cash_amount AS amount,
                       e.cash_account_id, e.counterpart_account_id,
                       cash.name AS cash_account_name,
                       counterpart.name AS counterpart_account_name
                FROM journal_entries e
                JOIN accounts cash ON cash.id = e.cash_account_id
                JOIN accounts counterpart ON counterpart.id = e.counterpart_account_id
                WHERE e.company_id = $1
                  AND e.deleted_at IS NULL
                  AND e.entry_type IN ('cash_in', 'cash_out')
                ORDER BY e.entry_date DESC, e.entry_no DESC
                LIMIT 100
                "#,
            )
            .bind(company_id)
            .fetch_all(pool)
            .await?;
            (account_options, flows)
        }
        None => (Vec::new(), Vec::new()),
    };

    Ok(view! {
        page_heading(eyebrow: "Cash management", title: "Cash in & out", description: "Record receipts and payments; each transaction creates a balanced journal entry.")
        if company_id.is_some() {
            <section class="panel">
                <div class="panel-heading">
                    <div>
                        <h2 class="panel-title">"Record a cash transaction"</h2>
                        <p class="panel-caption">"Select the cash account, counterpart account, direction, and amount."</p>
                    </div>
                </div>
                <div class="inline-edit">
                    <form method="POST" action=(href!(cash_flow_create)) class="form-grid">
                        <label>"Entry number"<input name="entry_no" placeholder="Leave blank to generate automatically"></label>
                        <label>"Date"<input name="entry_date" type="date" required="true"></label>
                        <label>"Reference"<input name="reference" placeholder="Receipt or invoice no."></label>
                        <label>"Description"<input name="memo" required="true" placeholder="What was received or paid?"></label>
                        <label>
                            "Direction"
                            <select name="direction">
                                <option value="cash_in">"Cash in (receipt)"</option>
                                <option value="cash_out">"Cash out (payment)"</option>
                            </select>
                        </label>
                        <label>
                            "Cash account"
                            <select name="cash_account_id" required="true">
                                                <option value="">"Select cash account"</option>
                                                for account in &account_options {
                                                    if account.account_type == "asset" {
                                                        <option value=(account.id.to_string())>
                                                            (account.code.clone()) " - " (account.name.clone())
                                                        </option>
                                                    }
                                                }
                            </select>
                        </label>
                        <label>
                            "Category / counterpart account"
                            <select name="counterpart_account_id" required="true">
                                <option value="">"Select account"</option>
                                for account in &account_options {
                                    <option value=(account.id.to_string())>
                                        (account.code.clone()) " - " (account.name.clone())
                                    </option>
                                }
                            </select>
                        </label>
                        <label>"Amount"<input name="amount" type="number" step="0.01" min="0.01" required="true" placeholder="0.00"></label>
                        <button class="button" type="submit">"Save as draft"</button>
                    </form>
                </div>
            </section>
            <section class="panel" style="margin-top: 20px;">
                <div class="panel-heading">
                    <div>
                        <h2 class="panel-title">"Cash transactions"</h2>
                        <p class="panel-caption">"Showing the latest 100 receipts and payments"</p>
                    </div>
                </div>
                if flows.is_empty() {
                    <div class="empty-state">
                        <strong>"No cash transactions yet"</strong>
                        "Record a receipt or payment above to start tracking cash movement."
                    </div>
                } else {
                    <div class="table-wrap">
                        <table>
                            <thead>
                                <tr>
                                    <th>"Entry"</th>
                                    <th>"Date"</th>
                                    <th>"Direction"</th>
                                    <th>"Description"</th>
                                    <th>"Cash account"</th>
                                    <th>"Category"</th>
                                    <th>"Amount"</th>
                                    <th>"Status"</th>
                                    <th>"Actions"</th>
                                </tr>
                            </thead>
                            <tbody>
                                for flow in flows {
                                    <tr>
                                        <td class="primary-cell">(flow.entry_no.clone())</td>
                                        <td>(flow.entry_date.format("%Y-%m-%d").to_string())</td>
                                        <td>
                                            if flow.direction == "cash_in" {
                                                <span class="cash-direction cash-in">"Cash in"</span>
                                            } else {
                                                <span class="cash-direction cash-out">"Cash out"</span>
                                            }
                                        </td>
                                        <td>
                                            if let Some(memo) = &flow.memo { (memo) } else { "-" }
                                            if let Some(reference) = &flow.reference {
                                                <small class="stat-note">"Ref: " (reference)</small>
                                            }
                                        </td>
                                        <td>(flow.cash_account_name)</td>
                                        <td>(flow.counterpart_account_name)</td>
                                        <td class="amount">(flow.amount.to_string())</td>
                                        <td>
                                            if flow.status == "posted" {
                                                <span class="status posted">"Posted"</span>
                                            } else {
                                                <span class="status draft">"Draft"</span>
                                            }
                                        </td>
                                        <td>
                                            if flow.status == "draft" {
                                                <details>
                                                    <summary>"Edit"</summary>
                                                    <form method="POST" action=(href!(cash_flow_update)) class="inline-edit">
                                                        <input type="hidden" name="id" value=(flow.id.to_string())>
                                                        <div class="form-grid">
                                                            <label>"Entry number"<input name="entry_no" value=(flow.entry_no.clone()) required="true"></label>
                                                            <label>"Date"<input name="entry_date" type="date" value=(flow.entry_date.format("%Y-%m-%d").to_string()) required="true"></label>
                                                            <label>"Reference"<input name="reference" value=(flow.reference.clone().unwrap_or_default())></label>
                                                            <label>"Description"<input name="memo" value=(flow.memo.clone().unwrap_or_default()) required="true"></label>
                                                            <label>"Amount"<input name="amount" type="number" step="0.01" min="0.01" value=(flow.amount.to_string()) required="true"></label>
                                                                <label>
                                                                    "Direction"
                                                                    <select name="direction">
                                                                        if flow.direction == "cash_in" {
                                                                            <option value="cash_in" selected="true">"Cash in"</option>
                                                                            <option value="cash_out">"Cash out"</option>
                                                                        } else {
                                                                            <option value="cash_in">"Cash in"</option>
                                                                            <option value="cash_out" selected="true">"Cash out"</option>
                                                                        }
                                                                    </select>
                                                                </label>
                                                                <label>
                                                                    "Cash account"
                                                                    <select name="cash_account_id" required="true">
                                                                        for account in &account_options {
                                                                            if account.account_type == "asset" {
                                                                                if account.id == flow.cash_account_id {
                                                                                    <option value=(account.id.to_string()) selected="true">
                                                                                        (account.code.clone()) " - " (account.name.clone())
                                                                                    </option>
                                                                                } else {
                                                                                    <option value=(account.id.to_string())>
                                                                                        (account.code.clone()) " - " (account.name.clone())
                                                                                    </option>
                                                                                }
                                                                            }
                                                                        }
                                                                    </select>
                                                                </label>
                                                                <label>
                                                                    "Category / counterpart"
                                                                    <select name="counterpart_account_id" required="true">
                                                                        for account in &account_options {
                                                                            if account.id == flow.counterpart_account_id {
                                                                                <option value=(account.id.to_string()) selected="true">
                                                                                    (account.code.clone()) " - " (account.name.clone())
                                                                                </option>
                                                                            } else {
                                                                                <option value=(account.id.to_string())>
                                                                                    (account.code.clone()) " - " (account.name.clone())
                                                                                </option>
                                                                            }
                                                                        }
                                                                    </select>
                                                                </label>
                                                            <button class="button" type="submit">"Save changes"</button>
                                                        </div>
                                                    </form>
                                                </details>
                                                <form method="POST" action=(href!(cash_flow_post))>
                                                    <input type="hidden" name="id" value=(flow.id.to_string())>
                                                    <button class="button button-secondary" type="submit">"Post"</button>
                                                </form>
                                                <form method="POST" action=(href!(cash_flow_delete))>
                                                    <input type="hidden" name="id" value=(flow.id.to_string())>
                                                    <button class="button button-secondary danger-link" type="submit">"Soft delete"</button>
                                                </form>
                                            } else {
                                                <span class="stat-note">"Reverse from Journals"</span>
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
                "Choose a company before recording or reviewing cash transactions."
                <p><a class="button" href="/login">"Select company"</a></p>
            </section>
        }
    })
}
#[route(POST "/cash-flows/create")]
pub(crate) async fn cash_flow_create(cx: &Cx, Form(form): Form<CashFlowForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" {
        bail!("Read-only users cannot perform this action");
    }
    let company_id = user.company_id;
    validate_cash_flow(&form)?;

    let pool = context::<PgPool>(cx);
    validate_cash_accounts(pool, company_id, &form).await?;

    let mut tx = pool.begin().await?;
    let prefix = if form.direction == "cash_in" {
        "CI"
    } else {
        "CO"
    };
    let entry_no = match form
        .entry_no
        .as_deref()
        .map(str::trim)
        .filter(|entry_no| !entry_no.is_empty())
    {
        Some(entry_no) => entry_no.to_string(),
        None => {
            sqlx::query_scalar::<_, String>("SELECT next_journal_number($1, $2, $3)")
                .bind(company_id)
                .bind(form.entry_date)
                .bind(prefix)
                .fetch_one(&mut *tx)
                .await?
        }
    };
    let entry_id = sqlx::query_scalar::<_, Uuid>(
        r#"
        INSERT INTO journal_entries
            (company_id, entry_no, entry_date, memo, reference, status, entry_type,
             cash_account_id, counterpart_account_id, cash_amount, created_by)
        VALUES ($1, $2, $3, $4, $5, 'draft', $6, $7, $8, $9, $10)
        RETURNING id
        "#,
    )
    .bind(company_id)
    .bind(&entry_no)
    .bind(form.entry_date)
    .bind(form.memo.as_deref().map(str::trim))
    .bind(form.reference.as_deref().map(str::trim))
    .bind(&form.direction)
    .bind(form.cash_account_id)
    .bind(form.counterpart_account_id)
    .bind(form.amount)
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?;

    insert_cash_lines(&mut tx, entry_id, &form).await?;
    tx.commit().await?;
    audit_record(
        pool,
        &user,
        "create",
        "cash_flow",
        Some(entry_id),
        serde_json::json!({ "entry_no": entry_no, "entry_type": form.direction, "amount": form.amount }),
    )
    .await;
    Ok(see_other(href!(cash_flows).resolve(cx)))
}

#[route(POST "/cash-flows/update")]
pub(crate) async fn cash_flow_update(cx: &Cx, Form(form): Form<CashFlowForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" {
        bail!("Read-only users cannot perform this action");
    }
    let company_id = user.company_id;
    let entry_id = form
        .id
        .ok_or_else(|| topcoat::Error::msg("Missing cash-flow entry ID"))?;
    validate_cash_flow(&form)?;

    let pool = context::<PgPool>(cx);
    validate_cash_accounts(pool, company_id, &form).await?;
    let mut tx = pool.begin().await?;
    let entry_no = form
        .entry_no
        .as_deref()
        .map(str::trim)
        .filter(|entry_no| !entry_no.is_empty());
    let updated = sqlx::query(
        r#"
        UPDATE journal_entries
        SET entry_no = COALESCE($1, entry_no), entry_date = $2, reference = $3, memo = $4,
            entry_type = $5, cash_account_id = $6,
            counterpart_account_id = $7, cash_amount = $8
        WHERE id = $9 AND company_id = $10 AND status = 'draft'
          AND deleted_at IS NULL AND entry_type IN ('cash_in', 'cash_out')
        "#,
    )
    .bind(entry_no)
    .bind(form.entry_date)
    .bind(form.reference.as_deref().map(str::trim))
    .bind(form.memo.as_deref().map(str::trim))
    .bind(&form.direction)
    .bind(form.cash_account_id)
    .bind(form.counterpart_account_id)
    .bind(form.amount)
    .bind(entry_id)
    .bind(company_id)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        bail!("Only active draft cash transactions in this company can be edited");
    }

    sqlx::query("DELETE FROM journal_lines WHERE journal_entry_id = $1")
        .bind(entry_id)
        .execute(&mut *tx)
        .await?;
    insert_cash_lines(&mut tx, entry_id, &form).await?;
    tx.commit().await?;
    audit_record(
        pool,
        &user,
        "update",
        "cash_flow",
        Some(entry_id),
        serde_json::json!({ "entry_type": form.direction, "amount": form.amount }),
    )
    .await;
    Ok(see_other(href!(cash_flows).resolve(cx)))
}

#[route(POST "/cash-flows/delete")]
pub(crate) async fn cash_flow_delete(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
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
        WHERE id = $1 AND company_id = $2 AND status = 'draft'
          AND deleted_at IS NULL AND entry_type IN ('cash_in', 'cash_out')
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        bail!("Only active draft cash transactions in this company can be deleted");
    }
    audit_record(
        pool,
        &user,
        "delete",
        "cash_flow",
        Some(form.id),
        serde_json::json!({}),
    )
    .await;
    Ok(see_other(href!(cash_flows).resolve(cx)))
}

#[route(POST "/cash-flows/post")]
pub(crate) async fn cash_flow_post(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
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
        SELECT post_journal_entry(id)
        FROM journal_entries
        WHERE id = $1 AND company_id = $2
          AND entry_type IN ('cash_in', 'cash_out') AND deleted_at IS NULL
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        bail!("Cash transaction not found in current company");
    }
    audit_record(
        pool,
        &user,
        "post",
        "cash_flow",
        Some(form.id),
        serde_json::json!({}),
    )
    .await;
    Ok(see_other(href!(cash_flows).resolve(cx)))
}

async fn validate_cash_accounts(
    pool: &PgPool,
    company_id: Uuid,
    form: &CashFlowForm,
) -> Result<()> {
    if form.cash_account_id == form.counterpart_account_id {
        bail!("Cash and counterpart accounts must be different");
    }
    let valid_cash_account = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM accounts
            WHERE id = $1 AND company_id = $2 AND account_type = 'asset'
              AND is_active AND deleted_at IS NULL
        )
        "#,
    )
    .bind(form.cash_account_id)
    .bind(company_id)
    .fetch_one(pool)
    .await?;
    let valid_counterpart = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM accounts
            WHERE id = $1 AND company_id = $2 AND is_active AND deleted_at IS NULL
        )
        "#,
    )
    .bind(form.counterpart_account_id)
    .bind(company_id)
    .fetch_one(pool)
    .await?;
    if !valid_cash_account || !valid_counterpart {
        bail!(
            "Choose active accounts belonging to the current company; cash account must be an asset"
        );
    }
    Ok(())
}

fn validate_cash_flow(form: &CashFlowForm) -> Result<()> {
    if !matches!(form.direction.as_str(), "cash_in" | "cash_out") {
        bail!("Direction must be cash_in or cash_out");
    }
    if form.amount <= Decimal::ZERO {
        bail!("Amount must be greater than zero");
    }
    Ok(())
}

async fn insert_cash_lines(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    entry_id: Uuid,
    form: &CashFlowForm,
) -> Result<()> {
    let (cash_debit, cash_credit, counterpart_debit, counterpart_credit) =
        if form.direction == "cash_in" {
            (form.amount, Decimal::ZERO, Decimal::ZERO, form.amount)
        } else {
            (Decimal::ZERO, form.amount, form.amount, Decimal::ZERO)
        };
    let mut builder = sqlx::QueryBuilder::new(
        "INSERT INTO journal_lines (journal_entry_id, account_id, description, debit, credit) ",
    );
    builder.push_values(
        [
            (
                form.cash_account_id,
                "Cash movement",
                cash_debit,
                cash_credit,
            ),
            (
                form.counterpart_account_id,
                "Counterpart",
                counterpart_debit,
                counterpart_credit,
            ),
        ],
        |mut row, (account_id, description, debit, credit)| {
            row.push_bind(entry_id)
                .push_bind(account_id)
                .push_bind(description)
                .push_bind(debit)
                .push_bind(credit);
        },
    );
    builder.build().execute(&mut **tx).await?;
    Ok(())
}
