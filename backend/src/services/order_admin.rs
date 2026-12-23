use crate::{
    audit,
    error::{AppError, AppResult},
    models::order::{Order, OrderStatus, OrderView},
    normalize_phone_no::normalize,
    pagination::{Page, clamp},
    repositories::orders as repo,
    services::orders::load_view,
};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

pub async fn list(
    db: &PgPool,
    filter: repo::Filter,
    page: Option<i64>,
    per_page: Option<i64>,
) -> AppResult<Page<Order>> {
    let (page, per_page) = clamp(page, per_page);
    let mut conn = db.acquire().await?;
    let (items, total) = repo::list(&mut conn, &filter, per_page, (page - 1) * per_page).await?;
    Ok(Page {
        items,
        page,
        per_page,
        total,
    })
}

pub async fn get(db: &PgPool, id: Uuid) -> AppResult<OrderView> {
    let mut conn = db.acquire().await?;
    repo::find(&mut conn, id)
        .await?
        .ok_or(AppError::NotFound("order"))?;
    load_view(&mut conn, id).await
}

/// Admins only start processing. Payment, delivery and expiry drive every other transition.
pub async fn start_processing(db: &PgPool, admin: Uuid, id: Uuid) -> AppResult<OrderView> {
    let mut tx = db.begin().await?;
    let order = repo::find_for_update(&mut tx, id)
        .await?
        .ok_or(AppError::NotFound("order"))?;
    if !order.status.can_transition_to(OrderStatus::Processing) || order.status != OrderStatus::Paid
    {
        return Err(AppError::Conflict(format!(
            "a {:?} order cannot be moved to processing",
            order.status
        )));
    }
    repo::set_status(&mut tx, id, OrderStatus::Processing).await?;
    repo::insert_order_history(
        &mut *tx,
        id,
        Some(order.status),
        OrderStatus::Processing,
        Some(admin),
        None,
    )
    .await?;
    audit::record(
        &mut *tx,
        Some(admin),
        "order.processing_started",
        Some(("order", id.to_string())),
        json!({}),
    )
    .await?;
    let view = load_view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

/// A guest who later registers proves ownership with token + phone, same as a guest lookup.
pub async fn claim(db: &PgPool, user: Uuid, token: Uuid, raw_phone: &str) -> AppResult<OrderView> {
    let phone = normalize(raw_phone).ok_or(AppError::NotFound("order"))?;
    let mut tx = db.begin().await?;
    let id = repo::claim(&mut tx, token, &phone, user)
        .await?
        .ok_or(AppError::NotFound("order"))?;
    audit::record(
        &mut *tx,
        Some(user),
        "order.claimed",
        Some(("order", id.to_string())),
        json!({}),
    )
    .await?;
    let view = load_view(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}
