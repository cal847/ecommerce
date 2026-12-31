//! Delivery business rules. No HTTP types.
use crate::{
    audit,
    error::{AppError, AppResult},
    models::{
        delivery::*,
        order::OrderStatus,
        payment::{Delivery, DeliveryStatus},
    },
    pagination::{Page, clamp},
    repositories::{deliveries as repo, orders, riders},
};
use serde_json::json;
use sqlx::{PgExecutor, PgPool};
use uuid::Uuid;

/// Assigning needs a paid or processing order. A paid order moves to processing here, so
/// the rider's later `picked_up` (processing -> out_for_delivery) is always legal.
pub fn plan_assign(delivery: DeliveryStatus, order: OrderStatus) -> AppResult<Option<OrderStatus>> {
    if !delivery.can_transition_to(DeliveryStatus::Assigned) {
        return Err(AppError::Conflict(format!(
            "a delivery that is {delivery:?} cannot be assigned"
        )));
    }
    match order {
        OrderStatus::Paid => Ok(Some(OrderStatus::Processing)),
        OrderStatus::Processing => Ok(None),
        other => Err(AppError::Conflict(format!(
            "order is {other:?}; only paid or processing orders can be assigned"
        ))),
    }
}

/// Returns the order status that the rider's report implies, or why it is refused.
pub fn plan_rider_update(
    current: DeliveryStatus,
    order: OrderStatus,
    requested: DeliveryStatus,
    note: Option<&str>,
) -> AppResult<OrderStatus> {
    let target = match requested {
        DeliveryStatus::PickedUp => OrderStatus::OutForDelivery,
        DeliveryStatus::Delivered => OrderStatus::Delivered,
        DeliveryStatus::Failed => OrderStatus::Processing, // back to the shop
        DeliveryStatus::Unassigned | DeliveryStatus::Assigned => {
            return Err(AppError::Validation(
                "riders can only set picked_up, delivered or failed".into(),
            ));
        }
    };
    if requested == DeliveryStatus::Failed && note.is_none() {
        return Err(AppError::Validation(
            "a note explaining the failed delivery is required".into(),
        ));
    }
    if !current.can_transition_to(requested) {
        return Err(AppError::Conflict(format!(
            "a delivery that is {current:?} cannot be marked {requested:?}"
        )));
    }
    if !order.can_transition_to(target) {
        return Err(AppError::Conflict(format!(
            "order is {order:?}; it cannot move to {target:?} yet"
        )));
    }
    Ok(target)
}

/// Privacy rules for what a customer sees about the rider.
pub fn to_tracking(r: TrackingRow) -> DeliveryTracking {
    use DeliveryStatus::*;
    let shows_rider = matches!(r.status, Assigned | PickedUp | Delivered);
    DeliveryTracking {
        status: r.status,
        rider_first_name: r
            .rider_name
            .as_deref()
            .and_then(|n| n.split_whitespace().next())
            .map(str::to_string)
            .filter(|_| shows_rider),
        rider_phone: r.rider_phone.filter(|_| r.status == PickedUp), // only while the parcel is with the rider
        assigned_at: r.assigned_at,
        delivered_at: r.delivered_at,
    }
}

pub async fn tracking(
    db: impl PgExecutor<'_>,
    order_id: Uuid,
) -> AppResult<Option<DeliveryTracking>> {
    Ok(repo::tracking_row(db, order_id).await?.map(to_tracking))
}

pub async fn list_riders(db: &PgPool) -> AppResult<Vec<RiderSummary>> {
    riders::list_active_with_workload(db).await
}

pub async fn admin_queue(
    db: &PgPool,
    filter: repo::AdminFilter,
    page: Option<i64>,
    per_page: Option<i64>,
) -> AppResult<Page<AdminDelivery>> {
    let (page, per_page) = clamp(page, per_page);
    let mut conn = db.acquire().await?;
    let (items, total) =
        repo::list_admin(&mut conn, &filter, per_page, (page - 1) * per_page).await?;
    Ok(Page {
        items,
        page,
        per_page,
        total,
    })
}

pub async fn list_for_rider(
    db: &PgPool,
    rider: Uuid,
    status: Option<DeliveryStatus>,
    page: Option<i64>,
    per_page: Option<i64>,
) -> AppResult<Page<RiderDelivery>> {
    let (page, per_page) = clamp(page, per_page);
    let mut conn = db.acquire().await?;
    let (items, total) =
        repo::list_for_rider(&mut conn, rider, status, per_page, (page - 1) * per_page).await?;
    Ok(Page {
        items,
        page,
        per_page,
        total,
    })
}

/// Lock order is order, then delivery: the same as payment settlement, so the two can't deadlock.
pub async fn assign(
    db: &PgPool,
    admin: Uuid,
    delivery_id: Uuid,
    rider_id: Uuid,
) -> AppResult<Delivery> {
    let mut tx = db.begin().await?;
    let probe = repo::find(&mut *tx, delivery_id)
        .await?
        .ok_or(AppError::NotFound("delivery"))?;
    let order = orders::find_for_update(&mut tx, probe.order_id)
        .await?
        .ok_or(AppError::NotFound("order"))?;
    let d = repo::find_for_update(&mut *tx, delivery_id)
        .await?
        .ok_or(AppError::NotFound("delivery"))?;

    let advance = plan_assign(d.status, order.status)?;
    if !riders::is_active_rider(&mut *tx, rider_id).await? {
        return Err(AppError::Validation(
            "that user is not an active rider".into(),
        ));
    }

    let updated = repo::assign(&mut *tx, delivery_id, rider_id).await?;
    if let Some(next) = advance {
        orders::set_status(&mut tx, order.id, next).await?;
        orders::insert_order_history(
            &mut *tx,
            order.id,
            Some(order.status),
            next,
            Some(admin),
            Some("rider assigned"),
        )
        .await?;
    }
    audit::record(
        &mut *tx,
        Some(admin),
        "delivery.assigned",
        Some(("delivery", delivery_id.to_string())),
        json!({ "order_id": order.id, "rider_id": rider_id, "previous_rider": d.rider_id }),
    )
    .await?;
    tx.commit().await?;
    Ok(updated)
}

pub async fn update_for_rider(
    db: &PgPool,
    rider: Uuid,
    id: Uuid,
    req: RiderStatusUpdate,
) -> AppResult<RiderUpdateResult> {
    let note = req.note.as_deref().map(str::trim).filter(|n| !n.is_empty());
    if note.is_some_and(|n| n.chars().count() > 500) {
        return Err(AppError::Validation(
            "note must be under 500 characters".into(),
        ));
    }

    let mut tx = db.begin().await?;
    let probe = repo::find_for_rider(&mut *tx, id, rider)
        .await?
        .ok_or(AppError::NotFound("delivery"))?;
    let order = orders::find_for_update(&mut tx, probe.order_id)
        .await?
        .ok_or(AppError::NotFound("order"))?;
    let d = repo::find_for_update(&mut *tx, id)
        .await?
        .ok_or(AppError::NotFound("delivery"))?;
    if d.rider_id != Some(rider) {
        return Err(AppError::NotFound("delivery"));
    }

    let target = plan_rider_update(d.status, order.status, req.status, note)?;

    repo::set_status(&mut *tx, id, req.status, note).await?;
    orders::set_status(&mut tx, order.id, target).await?;
    orders::insert_order_history(
        &mut *tx,
        order.id,
        Some(order.status),
        target,
        Some(rider),
        note,
    )
    .await?;
    tx.commit().await?;

    match req.status {
        DeliveryStatus::Failed => {
            tracing::warn!(rider = %rider, delivery_id = %id, order_id = %order.id, "delivery failed")
        }
        _ => {
            tracing::info!(rider = %rider, delivery_id = %id, order_id = %order.id, status = ?req.status, "delivery status updated")
        }
    }
    Ok(RiderUpdateResult {
        id,
        status: req.status,
        order_status: target,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use DeliveryStatus as D;
    use OrderStatus as O;

    #[test]
    fn assignment_rules() {
        assert_eq!(
            plan_assign(D::Unassigned, O::Paid).unwrap(),
            Some(O::Processing)
        );
        assert_eq!(plan_assign(D::Assigned, O::Processing).unwrap(), None); // reassignment
        assert_eq!(plan_assign(D::Failed, O::Processing).unwrap(), None);
        assert!(plan_assign(D::PickedUp, O::OutForDelivery).is_err());
        assert!(plan_assign(D::Unassigned, O::PendingPayment).is_err());
        assert!(plan_assign(D::Unassigned, O::Cancelled).is_err());
    }

    #[test]
    fn rider_update_rules() {
        assert_eq!(
            plan_rider_update(D::Assigned, O::Processing, D::PickedUp, None).unwrap(),
            O::OutForDelivery
        );
        assert_eq!(
            plan_rider_update(D::PickedUp, O::OutForDelivery, D::Delivered, None).unwrap(),
            O::Delivered
        );
        assert_eq!(
            plan_rider_update(D::PickedUp, O::OutForDelivery, D::Failed, Some("no answer"))
                .unwrap(),
            O::Processing
        );
        assert!(
            plan_rider_update(D::PickedUp, O::OutForDelivery, D::Failed, None).is_err(),
            "failure needs a note"
        );
        assert!(
            plan_rider_update(D::Assigned, O::Processing, D::Delivered, None).is_err(),
            "no skipping pickup"
        );
        assert!(
            plan_rider_update(D::Assigned, O::Processing, D::Assigned, None).is_err(),
            "riders can't assign"
        );
        assert!(plan_rider_update(D::Delivered, O::Delivered, D::PickedUp, None).is_err());
    }

    fn row(status: DeliveryStatus) -> TrackingRow {
        TrackingRow {
            status,
            rider_name: Some("Peter Otieno".into()),
            rider_phone: Some("254722000111".into()),
            assigned_at: None,
            delivered_at: None,
        }
    }

    #[test]
    fn customers_see_the_rider_only_when_it_helps() {
        let t = to_tracking(row(D::Unassigned));
        assert_eq!((t.rider_first_name, t.rider_phone), (None, None));
        let t = to_tracking(row(D::Assigned));
        assert_eq!(
            (t.rider_first_name.as_deref(), t.rider_phone),
            (Some("Peter"), None)
        );
        let t = to_tracking(row(D::PickedUp));
        assert_eq!(
            (t.rider_first_name.as_deref(), t.rider_phone.as_deref()),
            (Some("Peter"), Some("254722000111"))
        );
        let t = to_tracking(row(D::Delivered));
        assert_eq!(
            t.rider_phone, None,
            "the number is hidden again once delivered"
        );
        assert_eq!(to_tracking(row(D::Failed)).rider_first_name, None);
    }
}
