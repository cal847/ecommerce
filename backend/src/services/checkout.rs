//! Cart -> order. One transaction: lock, check stock, snapshot prices, reserve, clear the cart.

use crate::{
    error::{AppError, AppResult},
    models::order::{CheckoutRequest, Order, OrderView},
    normalize_phone_no::normalize,
    services::{
        cart::{self, Owner},
        orders, settings,
    },
    validation::text,
};
use sqlx::PgPool;
use uuid::Uuid;

pub struct Placed {
    pub order: OrderView,
    pub created: bool, // false = this was a retry of an earlier request
}

#[derive(sqlx::FromRow)]
struct Line {
    variant_id: Uuid,
    quantity: i32,
    price_cents: i64,
    sku: String,
    variant_name: String,
    product_name: String,
    sellable: bool,
    on_hand: i32,
}

fn validate_key(key: &str) -> AppResult<&str> {
    let ok = (8..=64).contains(&key.len())
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !ok {
        return Err(AppError::Validation(
            "Idempotency-Key must be 8-64 characters: letters, digits, - or _".into(),
        ));
    }
    Ok(key)
}

fn empty_cart() -> AppError {
    AppError::Validation("your cart is empty".into())
}

pub async fn place_order(
    db: &PgPool,
    owner: Owner,
    idem_key: &str,
    req: CheckoutRequest,
) -> AppResult<Placed> {
    let key = validate_key(idem_key)?;
    let name = text("customer_name", &req.customer_name, 2, 100)?;
    let address = text("delivery_address", &req.delivery_address, 5, 300)?;
    let notes = req
        .delivery_notes
        .as_deref()
        .map(|n| text("delivery_notes", n, 1, 300))
        .transpose()?;
    let phone = normalize(&req.customer_phone)
        .ok_or_else(|| AppError::Validation("invalid phone number".into()))?;

    let (scope, user_id) = match owner {
        Owner::User(id) => (format!("user:{id}"), Some(id)),
        Owner::Guest(Some(token)) => (format!("cart:{token}"), None),
        Owner::Guest(None) => return Err(empty_cart()),
    };

    let mut tx = db.begin().await?;

    let (cart_id, _) = cart::find_cart(&mut tx, owner)
        .await?
        .ok_or_else(empty_cart)?;
    // Locking the cart serialises double-clicks and retries, so the check below can't be raced.
    cart::lock_cart(&mut tx, cart_id).await?;

    // Retry of a request that already succeeded: return that order, create nothing.
    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM orders WHERE idempotency_scope = $1 AND idempotency_key = $2",
    )
    .bind(&scope)
    .bind(key)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = existing {
        return Ok(Placed {
            order: orders::load_view(&mut tx, id).await?,
            created: false,
        });
    }

    // Lock every variant row, in id order, so two checkouts can never wait on each other in a circle.
    // This is the same row lock adjust_stock takes.
    let lines = sqlx::query_as::<_, Line>(
        "SELECT ci.variant_id, ci.quantity, v.price_cents, v.sku, v.name AS variant_name,
                p.name AS product_name, (v.is_active AND p.is_active) AS sellable,
                v.stock_on_hand AS on_hand
         FROM cart_items ci
         JOIN product_variants v ON v.id = ci.variant_id
         JOIN products p ON p.id = v.product_id
         WHERE ci.cart_id = $1
         ORDER BY v.id
         FOR UPDATE OF v",
    )
    .bind(cart_id)
    .fetch_all(&mut *tx)
    .await?;
    if lines.is_empty() {
        return Err(empty_cart());
    }

    let mut problems = vec![];
    for l in &lines {
        if !l.sellable {
            problems.push(format!(
                "'{} {}' is no longer available",
                l.product_name, l.variant_name
            ));
            continue;
        }
        let reserved: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(quantity), 0)::bigint FROM stock_reservations
             WHERE variant_id = $1 AND status = 'active' AND expires_at > now()",
        )
        .bind(l.variant_id)
        .fetch_one(&mut *tx)
        .await?;
        let available = (l.on_hand as i64 - reserved).max(0);
        if l.quantity as i64 > available {
            problems.push(format!(
                "only {available} of '{} {}' left",
                l.product_name, l.variant_name
            ));
        }
    }
    if !problems.is_empty() {
        return Err(AppError::Conflict(problems.join("; ")));
    }

    // Prices come from the database, never from the client.
    let subtotal = lines
        .iter()
        .try_fold(0i64, |acc, l| {
            l.price_cents
                .checked_mul(l.quantity as i64)
                .and_then(|t| acc.checked_add(t))
        })
        .ok_or_else(|| AppError::Validation("order total is too large".into()))?;

    let cfg = settings::get(&mut tx).await?;
    if subtotal < cfg.min_order_cents {
        return Err(AppError::Validation(format!(
            "the minimum order is KES {}",
            cfg.min_order_cents / 100
        )));
    }
    let fee = settings::delivery_fee(subtotal, &cfg);

    let order = sqlx::query_as::<_, Order>(
        "INSERT INTO orders (user_id, customer_name, customer_phone, delivery_address, delivery_notes,
                             subtotal_cents, delivery_fee_cents, total_cents, idempotency_scope, idempotency_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING *",
    )
    .bind(user_id).bind(&name).bind(&phone).bind(&address).bind(&notes)
    .bind(subtotal).bind(fee).bind(subtotal + fee).bind(&scope).bind(key)
    .fetch_one(&mut *tx).await
    .map_err(|e| AppError::on_unique(e, "this checkout request is already being processed"))?;

    for l in &lines {
        sqlx::query(
            "INSERT INTO order_items (order_id, variant_id, product_name, variant_name, sku, unit_price_cents, quantity)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(order.id).bind(l.variant_id).bind(&l.product_name).bind(&l.variant_name)
        .bind(&l.sku).bind(l.price_cents).bind(l.quantity)
        .execute(&mut *tx).await?;

        sqlx::query(
            "INSERT INTO stock_reservations (order_id, variant_id, quantity, expires_at)
             VALUES ($1, $2, $3, now() + make_interval(mins => $4))",
        )
        .bind(order.id)
        .bind(l.variant_id)
        .bind(l.quantity)
        .bind(cfg.reservation_ttl_minutes)
        .execute(&mut *tx)
        .await?;
    }

    sqlx::query(
        "INSERT INTO order_status_history (order_id, from_status, to_status, changed_by, note)
         VALUES ($1, NULL, 'pending_payment', $2, 'order placed')",
    )
    .bind(order.id)
    .bind(user_id)
    .execute(&mut *tx)
    .await?;

    cart::clear_items(&mut tx, cart_id).await?;
    let view = orders::load_view(&mut tx, order.id).await?;
    tx.commit().await?; // any early return above rolled back: no order, no holds, cart untouched

    tracing::info!(order_id = %order.id, order_number = order.order_number,
        total_cents = order.total_cents, lines = lines.len(), guest = user_id.is_none(), "order placed");
    Ok(Placed {
        order: view,
        created: true,
    })
}
