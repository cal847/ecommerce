use crate::{
    audit,
    auth::extractor::AuthUser,
    error::{AppError, AppResult},
    models::{delivery::RiderDelivery, order::OrderStatus, payment::DeliveryStatus},
    pagination::{Page, clamp},
    repositories,
    state::AppState,
};
use serde_json::json;
use uuid::Uuid;

pub async fn list_riders(
    state: &AppState,
) -> AppResult<Vec<crate::models::delivery::RiderSummary>> {
    repositories::deliveries::list_riders(&state.db).await
}

pub async fn assign(state: &AppState, admin: &AuthUser, id: Uuid, rider_id: Uuid) -> AppResult<()> {
    let mut tx = state.db.begin().await?;
    let (order_id, current, previous_rider) =
        repositories::deliveries::delivery_for_assignment(&mut tx, id)
            .await?
            .ok_or(AppError::NotFound("delivery"))?;

    if !current.can_transition_to(DeliveryStatus::Assigned) {
        return Err(AppError::Conflict(format!(
            "a delivery that is {current:?} cannot be assigned"
        )));
    }

    let order_status = repositories::deliveries::order_status(&mut tx, order_id).await?;
    if !matches!(order_status, OrderStatus::Paid | OrderStatus::Processing) {
        return Err(AppError::Conflict(format!(
            "order is {order_status:?}; only paid or processing orders can be assigned"
        )));
    }

    if !repositories::deliveries::active_rider_exists(&mut tx, rider_id).await? {
        return Err(AppError::Validation(
            "that user is not an active rider".into(),
        ));
    }

    repositories::deliveries::assign(&mut tx, id, rider_id).await?;
    audit::record(
        &mut *tx,
        Some(admin.id),
        "delivery.assigned",
        Some(("delivery", id.to_string())),
        json!({ "order_id": order_id, "rider_id": rider_id, "previous_rider": previous_rider }),
    )
    .await?;
    tx.commit().await?;
    tracing::info!(actor = %admin.id, delivery_id = %id, rider = %rider_id, "rider assigned");
    Ok(())
}

pub async fn list_for_rider(
    state: &AppState,
    rider_id: Uuid,
    status: Option<DeliveryStatus>,
    page: Option<i64>,
    per_page: Option<i64>,
) -> AppResult<Page<RiderDelivery>> {
    let (page, per_page) = clamp(page, per_page);
    let (total, items) = repositories::deliveries::list_for_rider(
        &state.db,
        rider_id,
        status,
        per_page,
        (page - 1) * per_page,
    )
    .await?;
    Ok(Page {
        items,
        page,
        per_page,
        total,
    })
}

pub async fn update_for_rider(
    state: &AppState,
    rider_id: Uuid,
    id: Uuid,
    status: DeliveryStatus,
    note: Option<String>,
) -> AppResult<OrderStatus> {
    let new_order_status = match status {
        DeliveryStatus::PickedUp => OrderStatus::OutForDelivery,
        DeliveryStatus::Delivered => OrderStatus::Delivered,
        DeliveryStatus::Failed => OrderStatus::Processing,
        DeliveryStatus::Unassigned | DeliveryStatus::Assigned => {
            return Err(AppError::Validation(
                "riders can only set picked_up, delivered or failed".into(),
            ));
        }
    };
    let note = note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty());
    if note.is_some_and(|note| note.len() > 500) {
        return Err(AppError::Validation(
            "note must be under 500 characters".into(),
        ));
    }
    if status == DeliveryStatus::Failed && note.is_none() {
        return Err(AppError::Validation(
            "a note explaining the failed delivery is required".into(),
        ));
    }

    let mut tx = state.db.begin().await?;
    let (order_id, current) = repositories::deliveries::delivery_for_rider(&mut tx, id, rider_id)
        .await?
        .ok_or(AppError::NotFound("delivery"))?;
    if !current.can_transition_to(status) {
        return Err(AppError::Conflict(format!(
            "a delivery that is {current:?} cannot be marked {status:?}"
        )));
    }

    let order_status = repositories::deliveries::order_status_for_update(&mut tx, order_id).await?;
    if !order_status.can_transition_to(new_order_status) {
        return Err(AppError::Conflict(format!(
            "order is {order_status:?}; it cannot move to {new_order_status:?} yet"
        )));
    }
    repositories::deliveries::update_delivery_status(&mut tx, id, status, note).await?;
    repositories::deliveries::update_order_status(&mut tx, order_id, new_order_status).await?;
    repositories::deliveries::record_status_history(
        &mut tx,
        order_id,
        order_status,
        new_order_status,
        rider_id,
        note,
    )
    .await?;
    tx.commit().await?;

    match status {
        DeliveryStatus::Failed => {
            tracing::warn!(rider = %rider_id, delivery_id = %id, order_id = %order_id, "delivery failed")
        }
        _ => tracing::info!(
            rider = %rider_id,
            delivery_id = %id,
            order_id = %order_id,
            status = ?status,
            "delivery status updated"
        ),
    }
    Ok(new_order_status)
}
