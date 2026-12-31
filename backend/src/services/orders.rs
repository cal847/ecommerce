use crate::{
    error::{AppError, AppResult},
    models::order::{Order, OrderStatus, OrderView},
    normalize_phone_no::normalize,
    pagination::{Page, clamp},
    repositories,
};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

/// Proof of ownership. Phone is already normalised by the caller.
pub enum Access {
    Owner(Uuid),
    Phone(String),
}

pub async fn load_view(conn: &mut PgConnection, id: Uuid) -> AppResult<OrderView> {
    let parts = repositories::orders::load_view(&mut *conn, id).await?;
    let delivery = crate::services::deliveries::tracking(&mut *conn, id).await?;
    Ok(OrderView {
        order: parts.order,
        items: parts.items,
        payment_expires_at: parts.payment_expires_at,
        delivery,
    })
}

/// Wrong token, wrong phone and someone else's order are all the same "not found",
/// so order tokens can't be probed.
async fn find_id(
    conn: &mut PgConnection,
    token: Uuid,
    access: &Access,
    for_update: bool,
) -> AppResult<Uuid> {
    let id: Option<Uuid> = match access {
        Access::Owner(user) => {
            repositories::orders::find_for_owner(conn, token, *user, for_update).await?
        }
        Access::Phone(phone) => {
            repositories::orders::find_for_phone(conn, token, phone, for_update).await?
        }
    };
    id.ok_or(AppError::NotFound("order"))
}

pub async fn get(db: &PgPool, token: Uuid, access: Access) -> AppResult<OrderView> {
    let mut conn = db.acquire().await?;
    let id = find_id(&mut conn, token, &access, false).await?;
    load_view(&mut conn, id).await
}

pub async fn lookup(db: &PgPool, token: Uuid, phone: &str) -> AppResult<OrderView> {
    let phone = normalize(phone).ok_or(AppError::NotFound("order"))?;
    get(db, token, Access::Phone(phone)).await
}

pub async fn cancel_request(
    db: &PgPool,
    token: Uuid,
    user_id: Option<Uuid>,
    phone: Option<String>,
) -> AppResult<OrderView> {
    let (access, actor) = match user_id {
        Some(id) => (Access::Owner(id), Some(id)),
        None => {
            let phone = phone.ok_or_else(|| AppError::Validation("phone is required".into()))?;
            (
                Access::Phone(normalize(&phone).ok_or(AppError::NotFound("order"))?),
                None,
            )
        }
    };
    cancel(db, token, access, actor).await
}

pub async fn history(
    db: &PgPool,
    user: Uuid,
    page: Option<i64>,
    per_page: Option<i64>,
) -> AppResult<Page<Order>> {
    let (page, per_page) = clamp(page, per_page);
    let (total, items) =
        repositories::orders::history(db, user, per_page, (page - 1) * per_page).await?;
    Ok(Page {
        items,
        page,
        per_page,
        total,
    })
}

/// Customer cancels an unpaid order and frees the stock.
pub async fn cancel(
    db: &PgPool,
    token: Uuid,
    access: Access,
    actor: Option<Uuid>,
) -> AppResult<OrderView> {
    let mut tx = db.begin().await?;
    let id = find_id(&mut tx, token, &access, true).await?;

    let status = repositories::orders::status(&mut tx, id).await?;
    if !status.can_transition_to(OrderStatus::Cancelled) {
        return Err(AppError::Conflict(format!(
            "this order is {status:?} and can no longer be cancelled"
        )));
    }
    let paying = repositories::orders::has_pending_payment(&mut tx, id).await?;
    if paying {
        return Err(AppError::Conflict(
            "a payment is in progress; wait for it to finish".into(),
        ));
    }

    repositories::orders::cancel_order(&mut tx, id).await?;
    repositories::orders::record_cancellation(&mut tx, id, actor).await?;

    let view = load_view(&mut tx, id).await?;
    tx.commit().await?;
    tracing::info!(order_id = %id, "order cancelled by customer");
    Ok(view)
}

/// Background job: cancel unpaid orders whose holds have all lapsed. Returns how many.
/// SKIP LOCKED means an order that a payment handler is working on right now is left alone.
pub async fn expire_stale(db: &PgPool) -> AppResult<i64> {
    repositories::orders::expire_stale(db).await
}
