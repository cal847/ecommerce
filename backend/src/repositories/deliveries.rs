use crate::{
    error::AppResult,
    models::{
        delivery::{AdminDelivery, RiderDelivery, TrackingRow},
        payment::{Delivery, DeliveryStatus},
    },
};
use sqlx::{PgConnection, PgExecutor, Postgres, QueryBuilder};
use uuid::Uuid;

pub async fn create_unassigned(db: impl PgExecutor<'_>, order_id: Uuid) -> AppResult<()> {
    sqlx::query("INSERT INTO deliveries (order_id) VALUES ($1) ON CONFLICT (order_id) DO NOTHING")
        .bind(order_id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn find(db: impl PgExecutor<'_>, id: Uuid) -> AppResult<Option<Delivery>> {
    Ok(sqlx::query_as("SELECT * FROM deliveries WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?)
}

pub async fn find_for_update(db: impl PgExecutor<'_>, id: Uuid) -> AppResult<Option<Delivery>> {
    Ok(
        sqlx::query_as("SELECT * FROM deliveries WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(db)
            .await?,
    )
}

/// Ownership is part of the query: someone else's delivery is simply not found.
pub async fn find_for_rider(
    db: impl PgExecutor<'_>,
    id: Uuid,
    rider: Uuid,
) -> AppResult<Option<Delivery>> {
    Ok(
        sqlx::query_as("SELECT * FROM deliveries WHERE id = $1 AND rider_id = $2")
            .bind(id)
            .bind(rider)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn assign(db: impl PgExecutor<'_>, id: Uuid, rider: Uuid) -> AppResult<Delivery> {
    Ok(sqlx::query_as(
        "UPDATE deliveries SET rider_id = $2, status = 'assigned', assigned_at = now() WHERE id = $1 RETURNING *",
    )
    .bind(id).bind(rider).fetch_one(db).await?)
}

pub async fn set_status(
    db: impl PgExecutor<'_>,
    id: Uuid,
    status: DeliveryStatus,
    note: Option<&str>,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE deliveries SET status = $2,
             delivered_at = CASE WHEN $2::delivery_status = 'delivered' THEN now() ELSE delivered_at END,
             notes = COALESCE($3, notes)
         WHERE id = $1",
    )
    .bind(id).bind(status).bind(note).execute(db).await?;
    Ok(())
}

pub async fn has_active_for_rider(db: impl PgExecutor<'_>, rider: Uuid) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM deliveries WHERE rider_id = $1 AND status IN ('assigned', 'picked_up'))",
    )
    .bind(rider).fetch_one(db).await?)
}

pub async fn tracking_row(
    db: impl PgExecutor<'_>,
    order_id: Uuid,
) -> AppResult<Option<TrackingRow>> {
    Ok(sqlx::query_as(
        "SELECT d.status, u.full_name AS rider_name, u.phone AS rider_phone, d.assigned_at, d.delivered_at
         FROM deliveries d LEFT JOIN users u ON u.id = d.rider_id
         WHERE d.order_id = $1",
    )
    .bind(order_id).fetch_optional(db).await?)
}

// ---------- rider's own list ----------

fn push_rider_filter(
    qb: &mut QueryBuilder<Postgres>,
    rider: Uuid,
    status: Option<DeliveryStatus>,
) {
    qb.push(" WHERE d.rider_id = ").push_bind(rider);
    match status {
        Some(s) => {
            qb.push(" AND d.status = ").push_bind(s);
        }
        None => {
            qb.push(" AND d.status IN ('assigned', 'picked_up')");
        } // default: active work only
    }
}

pub async fn list_for_rider(
    conn: &mut PgConnection,
    rider: Uuid,
    status: Option<DeliveryStatus>,
    limit: i64,
    offset: i64,
) -> AppResult<(Vec<RiderDelivery>, i64)> {
    let mut count = QueryBuilder::new("SELECT COUNT(*) FROM deliveries d");
    push_rider_filter(&mut count, rider, status);
    let (total,): (i64,) = count.build_query_as().fetch_one(&mut *conn).await?;

    let mut rows = QueryBuilder::new(
        "SELECT d.id, d.order_id, o.order_number, d.status, o.customer_name, o.customer_phone,
                o.delivery_address, o.delivery_notes, d.assigned_at, d.delivered_at
         FROM deliveries d JOIN orders o ON o.id = d.order_id",
    );
    push_rider_filter(&mut rows, rider, status);
    rows.push(" ORDER BY d.assigned_at DESC NULLS LAST, d.id LIMIT ")
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset);
    let items = rows
        .build_query_as::<RiderDelivery>()
        .fetch_all(&mut *conn)
        .await?;
    Ok((items, total))
}

// ---------- admin queue ----------

#[derive(Default)]
pub struct AdminFilter {
    pub status: Option<DeliveryStatus>,
    pub rider_id: Option<Uuid>,
}

fn push_admin_filter(qb: &mut QueryBuilder<Postgres>, f: &AdminFilter) {
    qb.push(" WHERE TRUE");
    match f.status {
        Some(s) => {
            qb.push(" AND d.status = ").push_bind(s);
        }
        None => {
            qb.push(" AND d.status <> 'delivered'");
        } // default: everything still open
    }
    if let Some(r) = f.rider_id {
        qb.push(" AND d.rider_id = ").push_bind(r);
    }
}

pub async fn list_admin(
    conn: &mut PgConnection,
    f: &AdminFilter,
    limit: i64,
    offset: i64,
) -> AppResult<(Vec<AdminDelivery>, i64)> {
    let mut count = QueryBuilder::new("SELECT COUNT(*) FROM deliveries d");
    push_admin_filter(&mut count, f);
    let (total,): (i64,) = count.build_query_as().fetch_one(&mut *conn).await?;

    let mut rows = QueryBuilder::new(
        "SELECT d.id, d.order_id, o.order_number, d.status, o.customer_name, o.delivery_address,
                o.total_cents, d.rider_id, u.full_name AS rider_name, d.assigned_at, d.created_at
         FROM deliveries d
         JOIN orders o ON o.id = d.order_id
         LEFT JOIN users u ON u.id = d.rider_id",
    );
    push_admin_filter(&mut rows, f);
    rows.push(" ORDER BY d.created_at, d.id LIMIT ")
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset); // oldest first: the longest-waiting parcel is on top
    let items = rows
        .build_query_as::<AdminDelivery>()
        .fetch_all(&mut *conn)
        .await?;
    Ok((items, total))
}
