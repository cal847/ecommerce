use crate::error::AppResult;
use uuid::Uuid;

/// Works with a pool OR a transaction (`&mut *tx`), so admin changes and their
/// audit row commit or roll back together.
pub async fn record<'e, E>(
    db: E,
    actor: Option<Uuid>,
    action: &str,
    entity: Option<(&str, String)>,
    metadata: serde_json::Value,
) -> AppResult<()>
where
    E: sqlx::PgExecutor<'e>,
{
    let (etype, eid) = match entity {
        Some((t, id)) => (Some(t.to_string()), Some(id)),
        None => (None, None),
    };
    sqlx::query(
        "INSERT INTO audit_log (actor_id, action, entity_type, entity_id, metadata)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(actor)
    .bind(action)
    .bind(etype)
    .bind(eid)
    .bind(metadata)
    .execute(db)
    .await?;
    tracing::info!(target: "audit", action, actor = ?actor, "audit event");
    Ok(())
}
