use axum::{
    extract::{Path, State},
    routing::{get, post},
    Json, Router,
};
use rust_decimal::Decimal;
use serde::Deserialize;
use uuid::Uuid;

use crate::models::journal::{CreateJournalReq, JournalEntry, JournalLine, UpdateJournalReq};
use crate::{app::AppState, error::AppError};

#[derive(Deserialize)]
pub struct PaginationParams {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", post(create_journal).get(list_journals))
        .route(
            "/{id}",
            get(get_journal).put(update_journal).delete(delete_journal),
        )
        .route("/{id}/post", post(post_journal))
        .route("/{id}/reverse", post(reverse_journal))
}

async fn create_journal(
    State(st): State<AppState>,
    Json(req): Json<CreateJournalReq>,
) -> Result<Json<JournalEntry>, AppError> {
    validate_journal_lines(&req.lines)?;
    let entry_type = req.entry_type.as_deref().unwrap_or("general");
    if entry_type != "general" {
        return Err(AppError::BadRequest(
            "Use the cash-flow workflow for cash receipts and payments".to_string(),
        ));
    }

    let mut tx = st.db.begin().await?;
    validate_accounts_for_company(&mut tx, req.company_id, &req.lines).await?;

    let entry = sqlx::query_as::<_, JournalEntry>(
        r#"
        INSERT INTO journal_entries
            (company_id, entry_no, entry_date, memo, status, entry_type, reference)
        VALUES ($1,$2,$3,$4,'draft',$5,$6)
        RETURNING id, company_id, entry_no, entry_date, memo, status,
                  entry_type, reference, reversal_of_id
        "#,
    )
    .bind(req.company_id)
    .bind(req.entry_no)
    .bind(req.entry_date)
    .bind(req.memo)
    .bind(entry_type)
    .bind(req.reference)
    .fetch_one(&mut *tx)
    .await?;

    // Bulk insert menggunakan QueryBuilder
    let mut query_builder = sqlx::QueryBuilder::new(
        "INSERT INTO journal_lines (journal_entry_id, account_id, description, debit, credit) ",
    );

    query_builder.push_values(req.lines, |mut b, line| {
        b.push_bind(entry.id)
            .push_bind(line.account_id)
            .push_bind(line.description)
            .push_bind(line.debit)
            .push_bind(line.credit);
    });

    let query = query_builder.build();
    query.execute(&mut *tx).await?;

    tx.commit().await?;
    Ok(Json(entry))
}

async fn list_journals(
    State(st): State<AppState>,
    axum::extract::Query(params): axum::extract::Query<PaginationParams>,
) -> Result<Json<Vec<JournalEntry>>, AppError> {
    let limit = params.limit.unwrap_or(50);
    let offset = params.offset.unwrap_or(0);
    if !(1..=200).contains(&limit) || offset < 0 {
        return Err(AppError::BadRequest(
            "limit must be between 1 and 200 and offset cannot be negative".to_string(),
        ));
    }

    let rows = sqlx::query_as::<_, JournalEntry>(
        r#"
        SELECT id, company_id, entry_no, entry_date, memo, status,
               entry_type, reference, reversal_of_id
        FROM journal_entries
        WHERE deleted_at IS NULL
        ORDER BY entry_date DESC, entry_no DESC
        LIMIT $1 OFFSET $2
        "#,
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(&st.db)
    .await?;

    Ok(Json(rows))
}

async fn get_journal(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query_as::<_, JournalEntry>(
        r#"
        SELECT id, company_id, entry_no, entry_date, memo, status,
               entry_type, reference, reversal_of_id
        FROM journal_entries
        WHERE id = $1 AND deleted_at IS NULL
        "#,
    )
    .bind(id)
    .fetch_optional(&st.db)
    .await?;

    let entry = row.ok_or(AppError::NotFound)?;
    let lines = sqlx::query_as::<_, JournalLine>(
        r#"
        SELECT jl.id, jl.account_id, a.code AS account_code, a.name AS account_name,
               jl.description, jl.debit, jl.credit
        FROM journal_lines jl
        JOIN accounts a ON a.id = jl.account_id
        WHERE jl.journal_entry_id = $1
        ORDER BY a.code
        "#,
    )
    .bind(id)
    .fetch_all(&st.db)
    .await?;

    Ok(Json(serde_json::json!({ "entry": entry, "lines": lines })))
}

async fn update_journal(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateJournalReq>,
) -> Result<Json<JournalEntry>, AppError> {
    validate_journal_lines(&req.lines)?;

    let mut tx = st.db.begin().await?;
    let entry = sqlx::query_as::<_, JournalEntry>(
        r#"
        UPDATE journal_entries
        SET entry_no = $2, entry_date = $3, memo = $4, reference = $5
        WHERE id = $1 AND status = 'draft' AND deleted_at IS NULL
        RETURNING id, company_id, entry_no, entry_date, memo, status,
                  entry_type, reference, reversal_of_id
        "#,
    )
    .bind(id)
    .bind(req.entry_no)
    .bind(req.entry_date)
    .bind(req.memo)
    .bind(req.reference)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::BadRequest(
        "Only active draft entries can be edited".to_string(),
    ))?;
    validate_accounts_for_company(&mut tx, entry.company_id, &req.lines).await?;

    sqlx::query("DELETE FROM journal_lines WHERE journal_entry_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;

    let mut query_builder = sqlx::QueryBuilder::new(
        "INSERT INTO journal_lines (journal_entry_id, account_id, description, debit, credit) ",
    );
    query_builder.push_values(req.lines, |mut b, line| {
        b.push_bind(id)
            .push_bind(line.account_id)
            .push_bind(line.description)
            .push_bind(line.debit)
            .push_bind(line.credit);
    });
    query_builder.build().execute(&mut *tx).await?;

    tx.commit().await?;
    Ok(Json(entry))
}

async fn delete_journal(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let result = sqlx::query(
        r#"
        UPDATE journal_entries
        SET deleted_at = now()
        WHERE id = $1 AND status = 'draft' AND deleted_at IS NULL
        RETURNING id
        "#,
    )
    .bind(id)
    .fetch_optional(&st.db)
    .await?;

    if result.is_none() {
        return Err(AppError::BadRequest(
            "Only active draft entries can be deleted; reverse posted entries instead.".to_string(),
        ));
    }

    Ok(Json(serde_json::json!({ "status": "deleted", "id": id })))
}

async fn reverse_journal(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<JournalEntry>, AppError> {
    let mut tx = st.db.begin().await?;
    let source = sqlx::query_as::<_, JournalEntry>(
        r#"
        SELECT id, company_id, entry_no, entry_date, memo, status,
               entry_type, reference, reversal_of_id
        FROM journal_entries
        WHERE id = $1 AND deleted_at IS NULL AND status = 'posted'
        FOR UPDATE
        "#,
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::BadRequest(
        "Only active posted entries can be reversed".to_string(),
    ))?;

    let reversal_id = Uuid::new_v4();
    let entry_no = format!("REV-{}-{}", source.entry_no, &reversal_id.to_string()[..8]);
    let memo = Some(format!("Reversal of {}", source.entry_no));
    sqlx::query(
        r#"
        INSERT INTO journal_entries
            (id, company_id, entry_no, entry_date, memo, status, entry_type, reference, reversal_of_id)
        VALUES ($1, $2, $3, CURRENT_DATE, $4, 'draft', 'reversal', $5, $6)
        "#,
    )
    .bind(reversal_id)
    .bind(source.company_id)
    .bind(entry_no)
    .bind(memo)
    .bind(source.entry_no)
    .bind(id)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        r#"
        INSERT INTO journal_lines (journal_entry_id, account_id, description, debit, credit)
        SELECT $1, account_id, description, credit, debit
        FROM journal_lines
        WHERE journal_entry_id = $2
        "#,
    )
    .bind(reversal_id)
    .bind(id)
    .execute(&mut *tx)
    .await?;

    sqlx::query("SELECT post_journal_entry($1)")
        .bind(reversal_id)
        .execute(&mut *tx)
        .await?;

    let reversal = sqlx::query_as::<_, JournalEntry>(
        r#"
        SELECT id, company_id, entry_no, entry_date, memo, status,
               entry_type, reference, reversal_of_id
        FROM journal_entries WHERE id = $1
        "#,
    )
    .bind(reversal_id)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(Json(reversal))
}

async fn post_journal(
    State(st): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    sqlx::query("SELECT post_journal_entry($1)")
        .bind(id)
        .execute(&st.db)
        .await?;

    Ok(Json(serde_json::json!({ "status": "posted", "id": id })))
}

fn validate_journal_lines(
    lines: &[crate::models::journal::CreateJournalLineReq],
) -> Result<(), AppError> {
    if lines.len() < 2 {
        return Err(AppError::BadRequest(
            "A journal entry must contain at least two lines".to_string(),
        ));
    }

    if lines.iter().any(|line| {
        line.debit < Decimal::ZERO
            || line.credit < Decimal::ZERO
            || (line.debit > Decimal::ZERO && line.credit > Decimal::ZERO)
            || (line.debit == Decimal::ZERO && line.credit == Decimal::ZERO)
    }) {
        return Err(AppError::BadRequest(
            "Each journal line must have one positive debit or credit amount".to_string(),
        ));
    }

    let debit: Decimal = lines.iter().map(|line| line.debit).sum();
    let credit: Decimal = lines.iter().map(|line| line.credit).sum();
    if debit != credit {
        return Err(AppError::BadRequest(format!(
            "Journal not balanced: debit={debit} credit={credit}"
        )));
    }

    Ok(())
}

async fn validate_accounts_for_company(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    company_id: Uuid,
    lines: &[crate::models::journal::CreateJournalLineReq],
) -> Result<(), AppError> {
    let account_ids = lines.iter().map(|line| line.account_id).collect::<Vec<_>>();
    let valid_count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(DISTINCT id)
        FROM accounts
        WHERE id = ANY($1) AND company_id = $2
          AND is_active AND deleted_at IS NULL
        "#,
    )
    .bind(account_ids)
    .bind(company_id)
    .fetch_one(&mut **tx)
    .await?;

    let distinct_count = lines
        .iter()
        .map(|line| line.account_id)
        .collect::<std::collections::HashSet<_>>()
        .len() as i64;
    if valid_count != distinct_count {
        return Err(AppError::BadRequest(
            "Journal lines must use active accounts belonging to the same company".to_string(),
        ));
    }

    Ok(())
}
