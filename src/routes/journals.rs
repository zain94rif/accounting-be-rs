use axum::{
    extract::{Extension, Path, State},
    routing::{get, post},
    Json, Router,
};
use rust_decimal::Decimal;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    app::AppState,
    audit,
    auth::AuthUser,
    error::AppError,
    models::journal::{CreateJournalLineReq, JournalEntry, JournalLine, UpdateJournalReq},
};

#[derive(Deserialize)]
pub struct PaginationParams {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Deserialize)]
pub struct CreateJournalReq {
    pub entry_no: Option<String>,
    pub entry_date: chrono::NaiveDate,
    pub memo: Option<String>,
    pub reference: Option<String>,
    pub lines: Vec<CreateJournalLineReq>,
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
    Extension(user): Extension<AuthUser>,
    Json(req): Json<CreateJournalReq>,
) -> Result<Json<JournalEntry>, AppError> {
    user.require_write()?;
    validate_journal_lines(&req.lines)?;

    let mut tx = st.db.begin().await?;
    validate_accounts_for_company(&mut tx, user.company_id, &req.lines).await?;
    let entry_no = match req
        .entry_no
        .as_deref()
        .map(str::trim)
        .filter(|entry_no| !entry_no.is_empty())
    {
        Some(entry_no) => entry_no.to_string(),
        None => {
            sqlx::query_scalar::<_, String>("SELECT next_journal_number($1, $2, 'JV')")
                .bind(user.company_id)
                .bind(req.entry_date)
                .fetch_one(&mut *tx)
                .await?
        }
    };

    let entry = sqlx::query_as::<_, JournalEntry>(
        r#"
        INSERT INTO journal_entries
            (company_id, entry_no, entry_date, memo, status, entry_type, reference, created_by)
        VALUES ($1,$2,$3,$4,'draft','general',$5,$6)
        RETURNING id, company_id, entry_no, entry_date, memo, status,
                  entry_type, reference, reversal_of_id
        "#,
    )
    .bind(user.company_id)
    .bind(entry_no)
    .bind(req.entry_date)
    .bind(req.memo)
    .bind(req.reference)
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?;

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
    query_builder.build().execute(&mut *tx).await?;

    tx.commit().await?;
    audit::record(
        &st.db,
        &user,
        "create",
        "journal_entry",
        Some(entry.id),
        serde_json::json!({
            "entry_no": entry.entry_no,
            "entry_date": entry.entry_date,
            "entry_type": entry.entry_type,
            "status": entry.status
        }),
    )
    .await;
    Ok(Json(entry))
}

async fn list_journals(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    axum::extract::Query(params): axum::extract::Query<PaginationParams>,
) -> Result<Json<Vec<JournalEntry>>, AppError> {
    let (limit, offset) = pagination(params)?;

    let rows = sqlx::query_as::<_, JournalEntry>(
        r#"
        SELECT id, company_id, entry_no, entry_date, memo, status,
               entry_type, reference, reversal_of_id
        FROM journal_entries
        WHERE company_id = $1 AND deleted_at IS NULL
        ORDER BY entry_date DESC, entry_no DESC
        LIMIT $2 OFFSET $3
        "#,
    )
    .bind(user.company_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&st.db)
    .await?;

    Ok(Json(rows))
}

async fn get_journal(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let entry = sqlx::query_as::<_, JournalEntry>(
        r#"
        SELECT id, company_id, entry_no, entry_date, memo, status,
               entry_type, reference, reversal_of_id
        FROM journal_entries
        WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL
        "#,
    )
    .bind(id)
    .bind(user.company_id)
    .fetch_optional(&st.db)
    .await?
    .ok_or(AppError::NotFound)?;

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
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateJournalReq>,
) -> Result<Json<JournalEntry>, AppError> {
    user.require_write()?;
    validate_journal_lines(&req.lines)?;

    let mut tx = st.db.begin().await?;
    let entry = sqlx::query_as::<_, JournalEntry>(
        r#"
        UPDATE journal_entries
        SET entry_no = $2, entry_date = $3, memo = $4, reference = $5
        WHERE id = $1 AND company_id = $6 AND status = 'draft' AND deleted_at IS NULL
        RETURNING id, company_id, entry_no, entry_date, memo, status,
                  entry_type, reference, reversal_of_id
        "#,
    )
    .bind(id)
    .bind(req.entry_no)
    .bind(req.entry_date)
    .bind(req.memo)
    .bind(req.reference)
    .bind(user.company_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::BadRequest(
        "Only active draft entries in this company can be edited".to_string(),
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
    audit::record(
        &st.db,
        &user,
        "update",
        "journal_entry",
        Some(entry.id),
        serde_json::json!({ "entry_no": entry.entry_no, "entry_date": entry.entry_date }),
    )
    .await;
    Ok(Json(entry))
}

async fn delete_journal(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    user.require_write()?;
    let result = sqlx::query(
        r#"
        UPDATE journal_entries
        SET deleted_at = now()
        WHERE id = $1 AND company_id = $2 AND status = 'draft' AND deleted_at IS NULL
        RETURNING id
        "#,
    )
    .bind(id)
    .bind(user.company_id)
    .fetch_optional(&st.db)
    .await?;

    if result.is_none() {
        return Err(AppError::BadRequest(
            "Only active draft entries in this company can be deleted; reverse posted entries instead.".to_string(),
        ));
    }

    audit::record(
        &st.db,
        &user,
        "delete",
        "journal_entry",
        Some(id),
        serde_json::json!({}),
    )
    .await;
    Ok(Json(serde_json::json!({ "status": "deleted", "id": id })))
}

async fn reverse_journal(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> Result<Json<JournalEntry>, AppError> {
    user.require_write()?;
    let mut tx = st.db.begin().await?;
    let source = sqlx::query_as::<_, JournalEntry>(
        r#"
        SELECT id, company_id, entry_no, entry_date, memo, status,
               entry_type, reference, reversal_of_id
        FROM journal_entries
        WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL AND status = 'posted'
        FOR UPDATE
        "#,
    )
    .bind(id)
    .bind(user.company_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::BadRequest(
        "Only active posted entries in this company can be reversed".to_string(),
    ))?;

    let reversal_exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM journal_entries WHERE reversal_of_id = $1 AND deleted_at IS NULL)",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if reversal_exists {
        return Err(AppError::BadRequest(
            "This journal entry has already been reversed".to_string(),
        ));
    }

    let reversal_id = Uuid::new_v4();
    let entry_no = format!("REV-{}-{}", source.entry_no, &reversal_id.to_string()[..8]);
    let memo = Some(format!("Reversal of {}", source.entry_no));
    sqlx::query(
        r#"
        INSERT INTO journal_entries
            (id, company_id, entry_no, entry_date, memo, status, entry_type,
             reference, reversal_of_id, created_by)
        VALUES ($1, $2, $3, CURRENT_DATE, $4, 'draft', 'reversal', $5, $6, $7)
        "#,
    )
    .bind(reversal_id)
    .bind(source.company_id)
    .bind(entry_no)
    .bind(memo)
    .bind(source.entry_no)
    .bind(id)
    .bind(user.id)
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
    audit::record(
        &st.db,
        &user,
        "reverse",
        "journal_entry",
        Some(reversal.id),
        serde_json::json!({ "reversal_of": source.id, "entry_no": reversal.entry_no }),
    )
    .await;
    Ok(Json(reversal))
}

async fn post_journal(
    State(st): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    user.require_write()?;
    // post_journal_entry() hanya menerima ID; cek company dilakukan dulu agar
    // user tidak bisa memposting jurnal milik company lain.
    let owned = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM journal_entries WHERE id = $1 AND company_id = $2 AND deleted_at IS NULL)",
    )
    .bind(id)
    .bind(user.company_id)
    .fetch_one(&st.db)
    .await?;
    if !owned {
        return Err(AppError::NotFound);
    }

    sqlx::query("SELECT post_journal_entry($1)")
        .bind(id)
        .execute(&st.db)
        .await?;

    audit::record(
        &st.db,
        &user,
        "post",
        "journal_entry",
        Some(id),
        serde_json::json!({}),
    )
    .await;
    Ok(Json(serde_json::json!({ "status": "posted", "id": id })))
}

fn pagination(params: PaginationParams) -> Result<(i64, i64), AppError> {
    let limit = params.limit.unwrap_or(50);
    let offset = params.offset.unwrap_or(0);
    if !(1..=200).contains(&limit) || offset < 0 {
        return Err(AppError::BadRequest(
            "limit must be between 1 and 200 and offset cannot be negative".to_string(),
        ));
    }
    Ok((limit, offset))
}

fn validate_journal_lines(lines: &[CreateJournalLineReq]) -> Result<(), AppError> {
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
            "Each line must have either a positive debit or a positive credit, not both"
                .to_string(),
        ));
    }
    let debit: Decimal = lines.iter().map(|l| l.debit).sum();
    let credit: Decimal = lines.iter().map(|l| l.credit).sum();
    if debit != credit {
        return Err(AppError::BadRequest(format!(
            "Journal is not balanced: debit {debit} != credit {credit}"
        )));
    }
    Ok(())
}

async fn validate_accounts_for_company(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    company_id: Uuid,
    lines: &[CreateJournalLineReq],
) -> Result<(), AppError> {
    let ids: Vec<Uuid> = lines.iter().map(|l| l.account_id).collect();
    let count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(DISTINCT id) FROM accounts
        WHERE id = ANY($1) AND company_id = $2 AND is_active AND deleted_at IS NULL
        "#,
    )
    .bind(&ids)
    .bind(company_id)
    .fetch_one(&mut **tx)
    .await?;

    let unique: std::collections::HashSet<Uuid> = ids.into_iter().collect();
    if count as usize != unique.len() {
        return Err(AppError::BadRequest(
            "All journal accounts must belong to the current company and be active".to_string(),
        ));
    }
    Ok(())
}
