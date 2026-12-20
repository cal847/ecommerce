//! Cart -> order. One transaction: lock, check stock, snapshot prices, reserve, clear the cart.

use crate::{
    error::{AppError, AppResult},
    models::order::{CheckoutRequest, OrderView},
    normalize_phone_no::normalize,
    repositories,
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
    let existing = repositories::orders::checkout_id(&mut tx, &scope, key).await?;
    if let Some(id) = existing {
        return Ok(Placed {
            order: orders::load_view(&mut tx, id).await?,
            created: false,
        });
    }

    // Lock every variant row, in id order, so two checkouts can never wait on each other in a circle.
    // This is the same row lock adjust_stock takes.
    let lines = repositories::orders::checkout_lines(&mut tx, cart_id).await?;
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
        let reserved = repositories::orders::reserved_quantity(&mut tx, l.variant_id).await?;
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

    let order = repositories::orders::insert_order(
        &mut tx,
        user_id,
        &name,
        &phone,
        &address,
        &notes,
        subtotal,
        fee,
        subtotal + fee,
        &scope,
        key,
    )
    .await
    .map_err(|e| AppError::on_unique(e, "this checkout request is already being processed"))?;

    for l in &lines {
        repositories::orders::insert_order_item(&mut tx, order.id, l).await?;
        repositories::orders::insert_reservation(
            &mut tx,
            order.id,
            l.variant_id,
            l.quantity,
            cfg.reservation_ttl_minutes,
        )
        .await?;
    }

    repositories::orders::record_placed(&mut tx, order.id, user_id).await?;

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
