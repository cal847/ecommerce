use crate::error::AppResult;
use sqlx::PgPool;

pub async fn check(db: &PgPool) -> AppResult<()> {
    sqlx::query("SELECT 1").execute(db).await?;
    Ok(())
}
