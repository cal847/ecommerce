use crate::error::AppResult;
use uuid::Uuid;

pub async fn insert<'e, E>(
    db: E,
    actor: Option<Uuid>,
    action: &str,
    entity_type: Option<String>,
    entity_id: Option<String>,
    metadata: serde_json::Value,
) -> AppResult<()>
where
    E: sqlx::PgExecutor<'e>,
{
    sqlx::query(
        "INSERT INTO audit_log (actor_id, action, entity_type, entity_id, metadata)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(actor)
    .bind(action)
    .bind(entity_type)
    .bind(entity_id)
    .bind(metadata)
    .execute(db)
    .await?;
    Ok(())
}
