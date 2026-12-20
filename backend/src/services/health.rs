use crate::error::AppResult;
use sqlx::PgPool;

pub async fn check(db: &PgPool) -> AppResult<()> {
    crate::repositories::health::check(db).await
}
