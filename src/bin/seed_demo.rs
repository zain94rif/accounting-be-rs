use anyhow::{bail, Context};
use argon2::{
    password_hash::{PasswordHasher, SaltString},
    Argon2,
};
use rand::RngCore;
use rust_decimal::Decimal;
use sqlx::{postgres::PgPoolOptions, PgPool};
use uuid::Uuid;

const DEMO_COMPANY_ID: Uuid = Uuid::from_u128(0xacc0_0000_0000_4000_8000_0000_0000_0001);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();

    match std::env::var("APP_ENV").as_deref() {
        Ok("development" | "test") => {}
        _ => bail!("Seed is restricted to APP_ENV=development or APP_ENV=test"),
    }

    let database_url = std::env::var("DATABASE_URL").context("DATABASE_URL not set")?;
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .after_connect(|connection, _meta| {
            Box::pin(async move {
                sqlx::query(
                    "SELECT set_config('search_path', current_setting('search_path') || ', public', false)",
                )
                .execute(connection)
                .await?;
                Ok(())
            })
        })
        .connect(&database_url)
        .await
        .context("failed to connect to PostgreSQL")?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    seed(&pool).await?;
    let password = std::env::var("APP_BOOTSTRAP_PASSWORD")
        .unwrap_or_else(|_| "admin123".to_string());
    seed_demo_user(&pool, &password).await?;

    println!("Demo data is ready (company ID: {DEMO_COMPANY_ID})");
    println!("Demo login: admin@local / {password}");
    Ok(())
}

async fn seed_demo_user(pool: &PgPool, password: &str) -> anyhow::Result<()> {
    let mut salt_bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut salt_bytes);
    let salt = SaltString::encode_b64(&salt_bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .to_string();
    sqlx::query(
        r#"
        INSERT INTO users (company_id, email, password_hash, role)
        VALUES ($1, 'admin@local', $2, 'admin')
        ON CONFLICT (company_id, email) DO NOTHING
        "#,
    )
    .bind(DEMO_COMPANY_ID)
    .bind(hash)
    .execute(pool)
    .await?;
    Ok(())
}

async fn seed(pool: &PgPool) -> anyhow::Result<()> {
    sqlx::query(
        r#"
        INSERT INTO companies (id, name)
        VALUES ($1, 'Demo Accounting Company')
        ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name
        "#,
    )
    .bind(DEMO_COMPANY_ID)
    .execute(pool)
    .await?;

    let accounts = [
        ("1000", "Cash at Bank", "asset", "debit"),
        ("4000", "Sales Revenue", "revenue", "credit"),
        ("5000", "Office Supplies Expense", "expense", "debit"),
        ("1010", "Cash on Hand", "asset", "debit"),
    ];

    for (code, name, account_type, normal_balance) in accounts {
        sqlx::query(
            r#"
            INSERT INTO accounts (company_id, code, name, account_type, normal_balance)
            VALUES ($1, $2, $3, $4, $5)
            ON CONFLICT (company_id, code) DO UPDATE
            SET name = EXCLUDED.name,
                account_type = EXCLUDED.account_type,
                normal_balance = EXCLUDED.normal_balance,
                is_active = TRUE,
                deleted_at = NULL
            "#,
        )
        .bind(DEMO_COMPANY_ID)
        .bind(code)
        .bind(name)
        .bind(account_type)
        .bind(normal_balance)
        .execute(pool)
        .await?;
    }

    let cash_bank = account_id(pool, "1000").await?;
    let sales = account_id(pool, "4000").await?;
    let expense = account_id(pool, "5000").await?;

    seed_journal(
        pool,
        "DEMO-CASH-IN-001",
        "cash_in",
        "Customer payment",
        &[
            (cash_bank, "Cash received", "1250.00", "0.00"),
            (sales, "Service revenue", "0.00", "1250.00"),
        ],
        Some((cash_bank, sales, Decimal::new(125_000, 2))),
        true,
    )
    .await?;

    seed_journal(
        pool,
        "DEMO-CASH-OUT-001",
        "cash_out",
        "Office supplies purchase",
        &[
            (expense, "Office supplies", "180.00", "0.00"),
            (cash_bank, "Payment from bank", "0.00", "180.00"),
        ],
        Some((cash_bank, expense, Decimal::new(18_000, 2))),
        true,
    )
    .await?;

    seed_journal(
        pool,
        "DEMO-GENERAL-DRAFT-001",
        "general",
        "Opening cash transfer draft",
        &[
            (cash_bank, "Transfer received", "300.00", "0.00"),
            (sales, "Opening adjustment", "0.00", "300.00"),
        ],
        None,
        false,
    )
    .await?;

    Ok(())
}

async fn account_id(pool: &PgPool, code: &str) -> anyhow::Result<Uuid> {
    sqlx::query_scalar("SELECT id FROM accounts WHERE company_id = $1 AND code = $2")
        .bind(DEMO_COMPANY_ID)
        .bind(code)
        .fetch_one(pool)
        .await
        .with_context(|| format!("failed to find seeded account {code}"))
}

async fn seed_journal(
    pool: &PgPool,
    entry_no: &str,
    entry_type: &str,
    memo: &str,
    lines: &[(Uuid, &str, &str, &str)],
    cash_metadata: Option<(Uuid, Uuid, Decimal)>,
    post: bool,
) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    let entry_id = sqlx::query_scalar::<_, Uuid>(
        r#"
        INSERT INTO journal_entries
            (company_id, entry_no, entry_date, memo, status, entry_type,
             cash_account_id, counterpart_account_id, cash_amount)
        VALUES ($1, $2, CURRENT_DATE, $3, 'draft', $4, $5, $6, $7)
        ON CONFLICT (company_id, entry_no) DO NOTHING
        RETURNING id
        "#,
    )
    .bind(DEMO_COMPANY_ID)
    .bind(entry_no)
    .bind(memo)
    .bind(entry_type)
    .bind(cash_metadata.map(|values| values.0))
    .bind(cash_metadata.map(|values| values.1))
    .bind(cash_metadata.map(|values| values.2))
    .fetch_optional(&mut *tx)
    .await?;

    let Some(entry_id) = entry_id else {
        tx.rollback().await?;
        return Ok(());
    };

    for (account_id, description, debit, credit) in lines {
        let debit = debit.parse::<Decimal>()?;
        let credit = credit.parse::<Decimal>()?;
        sqlx::query(
            r#"
            INSERT INTO journal_lines
                (journal_entry_id, account_id, description, debit, credit)
            VALUES ($1, $2, $3, $4, $5)
            "#,
        )
        .bind(entry_id)
        .bind(account_id)
        .bind(description)
        .bind(debit)
        .bind(credit)
        .execute(&mut *tx)
        .await?;
    }

    if post {
        sqlx::query("SELECT post_journal_entry($1)")
            .bind(entry_id)
            .execute(&mut *tx)
            .await?;
    }

    tx.commit().await?;
    Ok(())
}
