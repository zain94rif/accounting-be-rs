use crate::ui::{
    auth::login,
    components::{empty_state, page_heading},
    shared::*,
};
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

#[page("/accounts")]
pub(crate) async fn accounts(cx: &Cx) -> Result<impl View> {
    let pool = context::<PgPool>(cx);
    let company_id = current_company(cx).await?;
    let accounts = match company_id {
        Some(company_id) => {
            sqlx::query_as::<_, AccountRow>(
                r#"
            SELECT id, code, name, account_type, normal_balance, is_active
            FROM accounts
            WHERE company_id = $1 AND deleted_at IS NULL
            ORDER BY code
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
        page_heading(eyebrow: "Setup", title: "Chart of Accounts", description: "A structured list of the accounts used to record your transactions.")
        if company_id.is_some() {
            <section class="panel">
                <div class="panel-heading">
                    <div>
                        <h2 class="panel-title">"Accounts"</h2>
                        <p class="panel-caption">"Showing up to 100 accounts, ordered by code"</p>
                    </div>
                    <span class="status posted">"Active workspace"</span>
                </div>
                if accounts.is_empty() {
                    empty_state(title: "No accounts found", description: "Accounts for this company will appear here.")
                } else {
                    <div class="table-wrap">
                        <table>
                            <thead>
                                <tr>
                                    <th>"Code"</th>
                                    <th>"Account name"</th>
                                    <th>"Type"</th>
                                    <th>"Status"</th>
                                    <th>"Actions"</th>
                                </tr>
                            </thead>
                            <tbody>
                                for account in accounts {
                                    <tr>
                                        <td class="primary-cell">(account.code.clone())</td>
                                        <td>(account.name.clone())</td>
                                        <td>(account.account_type.clone())</td>
                                        <td>
                                            if account.is_active {
                                                <span class="active-label">"Active"</span>
                                            } else {
                                                <span class="inactive-label">"Inactive"</span>
                                            }
                                        </td>
                                        <td>
                                            <details>
                                                <summary>"Edit"</summary>
                                                <form method="POST" action=(href!(account_update)) class="inline-edit">
                                                    <input type="hidden" name="id" value=(account.id.to_string())>
                                                    <div class="form-grid">
                                                        <label>"Code"<input name="code" value=(account.code.clone()) required="true"></label>
                                                        <label>"Name"<input name="name" value=(account.name.clone()) required="true"></label>
                                                        <label>"Type"<input name="account_type" value=(account.account_type.clone()) required="true"></label>
                                                        <label>"Normal balance"<input name="normal_balance" value=(account.normal_balance.clone()) required="true"></label>
                                                        if account.is_active {
                                                            <input type="hidden" name="is_active" value="true">
                                                        }
                                                        <button class="button" type="submit">"Save changes"</button>
                                                    </div>
                                                </form>
                                            </details>
                                            <form method="POST" action=(href!(account_delete))>
                                                <input type="hidden" name="id" value=(account.id.to_string())>
                                                <button class="button button-secondary danger-link" type="submit">"Soft delete"</button>
                                            </form>
                                        </td>
                                    </tr>
                                }
                            </tbody>
                        </table>
                    </div>
                }
                <div class="inline-edit">
                    <h2 class="panel-title">"Add an account"</h2>
                    <form method="POST" action=(href!(account_create)) class="form-grid">
                        <label>"Code"<input name="code" required="true" placeholder="e.g. 1100"></label>
                        <label>"Name"<input name="name" required="true" placeholder="Account name"></label>
                        <label>
                            "Type"
                            <select name="account_type">
                                <option value="asset">"Asset"</option>
                                <option value="liability">"Liability"</option>
                                <option value="equity">"Equity"</option>
                                <option value="revenue">"Revenue"</option>
                                <option value="expense">"Expense"</option>
                            </select>
                        </label>
                        <label>
                            "Normal balance"
                            <select name="normal_balance">
                                <option value="debit">"Debit"</option>
                                <option value="credit">"Credit"</option>
                            </select>
                        </label>
                        <button class="button" type="submit">"Create account"</button>
                    </form>
                </div>
            </section>
        } else {
            <section class="panel empty-state">
                <strong>"Select a company workspace"</strong>
                "Choose a company to browse its chart of accounts."
                <p><a class="button" href="/login">"Select company"</a></p>
            </section>
        }
    })
}

#[route(POST "/accounts/create")]
pub(crate) async fn account_create(
    cx: &Cx,
    Form(form): Form<AccountCreateForm>,
) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" {
        bail!("Read-only users cannot perform this action");
    }
    let company_id = user.company_id;

    validate_account_fields(&form.account_type, &form.normal_balance)?;
    let pool = context::<PgPool>(cx);
    sqlx::query(
        r#"
        INSERT INTO accounts (company_id, code, name, account_type, normal_balance)
        VALUES ($1, $2, $3, $4, $5)
        "#,
    )
    .bind(company_id)
    .bind(form.code.trim())
    .bind(form.name.trim())
    .bind(form.account_type)
    .bind(form.normal_balance)
    .execute(pool)
    .await?;

    audit_record(
        pool,
        &user,
        "create",
        "account",
        None,
        serde_json::json!({ "code": form.code.trim(), "name": form.name.trim() }),
    )
    .await;
    Ok(see_other(href!(accounts).resolve(cx)))
}

#[route(POST "/accounts/update")]
pub(crate) async fn account_update(
    cx: &Cx,
    Form(form): Form<AccountUpdateForm>,
) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" {
        bail!("Read-only users cannot perform this action");
    }
    let company_id = user.company_id;

    validate_account_fields(&form.account_type, &form.normal_balance)?;
    let is_active = form.is_active.is_some();
    let pool = context::<PgPool>(cx);
    let result = sqlx::query(
        r#"
        UPDATE accounts
        SET code = $1, name = $2, account_type = $3, normal_balance = $4, is_active = $5
        WHERE id = $6 AND company_id = $7 AND deleted_at IS NULL
        "#,
    )
    .bind(form.code.trim())
    .bind(form.name.trim())
    .bind(form.account_type)
    .bind(form.normal_balance)
    .bind(is_active)
    .bind(form.id)
    .bind(company_id)
    .execute(pool)
    .await?;

    if result.rows_affected() == 0 {
        bail!("Account not found in current company");
    }
    audit_record(
        pool,
        &user,
        "update",
        "account",
        Some(form.id),
        serde_json::json!({ "code": form.code.trim(), "name": form.name.trim() }),
    )
    .await;

    Ok(see_other(href!(accounts).resolve(cx)))
}

#[route(POST "/accounts/delete")]
pub(crate) async fn account_delete(cx: &Cx, Form(form): Form<RecordIdForm>) -> Result<SeeOther> {
    let Some(user) = current_user(cx).await? else {
        return Ok(see_other(href!(login).resolve(cx)));
    };
    if user.role == "viewer" {
        bail!("Read-only users cannot perform this action");
    }
    let company_id = user.company_id;

    let pool = context::<PgPool>(cx);
    let mut tx = pool.begin().await?;
    let used = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS(
            SELECT 1
            FROM journal_lines jl
            JOIN journal_entries je ON je.id = jl.journal_entry_id
            WHERE jl.account_id = $1 AND je.company_id = $2
        )
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .fetch_one(&mut *tx)
    .await?;

    if used {
        bail!("Account is used by journal entries; deactivate it instead");
    }

    let result = sqlx::query(
        r#"
        UPDATE accounts
        SET deleted_at = now(), is_active = false
        WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL
        "#,
    )
    .bind(form.id)
    .bind(company_id)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        bail!("Account not found in current company");
    }

    tx.commit().await?;
    audit_record(
        pool,
        &user,
        "delete",
        "account",
        Some(form.id),
        serde_json::json!({}),
    )
    .await;
    Ok(see_other(href!(accounts).resolve(cx)))
}

fn validate_account_fields(account_type: &str, normal_balance: &str) -> Result<()> {
    if !matches!(
        account_type,
        "asset" | "liability" | "equity" | "revenue" | "expense"
    ) {
        bail!("Invalid account type");
    }
    if !matches!(normal_balance, "debit" | "credit") {
        bail!("Invalid normal balance");
    }
    Ok(())
}
