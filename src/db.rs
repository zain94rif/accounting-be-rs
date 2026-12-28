use sqlx::{postgres::PgPoolOptions, PgPool};

pub async fn create_pool() -> Result<PgPool, sqlx::Error> {
    let db_url = std::env::var("DATABASE_URL").expect("DATABASE_URL not set");
    PgPoolOptions::new()
        .max_connections(10)
        // Keep the configured application schema first while allowing
        // extensions installed in PostgreSQL's public schema to resolve.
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
        .connect(&db_url)
        .await
}

#[allow(dead_code)]
pub async fn run_migrations(pool: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::migrate!("./migrations").run(pool).await?;
    Ok(())
}
