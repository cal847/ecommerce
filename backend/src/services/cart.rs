//! Cart business logic. No HTTP types in this file.

use std::collections::HashMap;

use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    error::{AppError, AppResult},
    models::cart::{AddToCart, CartLine, CartView},
};

pub const MAX_QTY: i32 = 20;
pub const MAX_LINES: i64 = 50;

/// Who is asking. The route layer works this out from the JWT and headers.
#[derive(Debug, Clone, Copy)]
pub enum Owner {
    User(Uuid),
    Guest(Option<Uuid>), // None = no token sent yet
}

/// (cart id, guest token). The token is only returned for guest carts.
pub(crate) type CartRef = (Uuid, Option<Uuid>);

// ---------- public operations ----------

pub async fn get(db: &PgPool, owner: Owner) -> AppResult<CartView> {
    let found = {
        let mut conn = db.acquire().await?;
        find_cart(&mut conn, owner).await?
    };
    match found {
        Some((id, token)) => load_view(db, id, token).await,
        None => Ok(CartView::empty()), // reading never creates a cart
    }
}

pub async fn add_item(db: &PgPool, owner: Owner, req: AddToCart) -> AppResult<CartView> {
    validate_qty(req.quantity)?;
    let mut tx = db.begin().await?;

    let sellable: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM product_variants v JOIN products p ON p.id = v.product_id
                       WHERE v.id = $1 AND v.is_active AND p.is_active)",
    )
    .bind(req.variant_id)
    .fetch_one(&mut *tx)
    .await?;
    if !sellable {
        return Err(AppError::Validation("that item is not available".into()));
    }

    let (cart_id, token) = find_or_create_cart(&mut tx, owner).await?;
    lock_cart(&mut tx, cart_id).await?; // serialise writers so the caps can't be raced past

    let existing: Option<i32> = sqlx::query_scalar(
        "SELECT quantity FROM cart_items WHERE cart_id = $1 AND variant_id = $2",
    )
    .bind(cart_id)
    .bind(req.variant_id)
    .fetch_optional(&mut *tx)
    .await?;
    let have = existing.unwrap_or(0);
    if have + req.quantity > MAX_QTY {
        return Err(AppError::Validation(format!(
            "you can order at most {MAX_QTY} of one item (you already have {have})"
        )));
    }
    if existing.is_none() {
        let lines: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cart_items WHERE cart_id = $1")
            .bind(cart_id)
            .fetch_one(&mut *tx)
            .await?;
        if lines >= MAX_LINES {
            return Err(AppError::Validation(format!(
                "your cart is full ({MAX_LINES} different items)"
            )));
        }
    }

    sqlx::query(
        "INSERT INTO cart_items (cart_id, variant_id, quantity) VALUES ($1, $2, $3)
         ON CONFLICT (cart_id, variant_id) DO UPDATE SET quantity = EXCLUDED.quantity",
    )
    .bind(cart_id)
    .bind(req.variant_id)
    .bind(have + req.quantity)
    .execute(&mut *tx)
    .await?;
    touch(&mut tx, cart_id).await?;
    tx.commit().await?; // an early return above rolls back, so a rejected add leaves no empty guest cart

    load_view(db, cart_id, token).await
}

pub async fn set_quantity(
    db: &PgPool,
    owner: Owner,
    variant_id: Uuid,
    quantity: i32,
) -> AppResult<CartView> {
    validate_qty(quantity)?; // to remove a line, use remove_item
    let (cart_id, token) = {
        let mut conn = db.acquire().await?;
        let found = find_cart(&mut conn, owner)
            .await?
            .ok_or(AppError::NotFound("cart item"))?;
        let changed = sqlx::query(
            "UPDATE cart_items SET quantity = $3 WHERE cart_id = $1 AND variant_id = $2",
        )
        .bind(found.0)
        .bind(variant_id)
        .bind(quantity)
        .execute(&mut *conn)
        .await?
        .rows_affected();
        if changed == 0 {
            return Err(AppError::NotFound("cart item"));
        }
        touch(&mut conn, found.0).await?;
        found
    };
    load_view(db, cart_id, token).await
}

/// Idempotent: removing something that isn't there is not an error.
pub async fn remove_item(db: &PgPool, owner: Owner, variant_id: Uuid) -> AppResult<CartView> {
    let found = {
        let mut conn = db.acquire().await?;
        let found = find_cart(&mut conn, owner).await?;
        if let Some((cart_id, _)) = found {
            sqlx::query("DELETE FROM cart_items WHERE cart_id = $1 AND variant_id = $2")
                .bind(cart_id)
                .bind(variant_id)
                .execute(&mut *conn)
                .await?;
            touch(&mut conn, cart_id).await?;
        }
        found
    };
    match found {
        Some((id, token)) => load_view(db, id, token).await,
        None => Ok(CartView::empty()),
    }
}

/// Folds a guest cart into the user's cart. Safe to call twice.
pub async fn merge(db: &PgPool, user_id: Uuid, guest_token: Option<Uuid>) -> AppResult<CartView> {
    let mut tx = db.begin().await?;

    let (cart_id, _) = find_or_create_cart(&mut tx, Owner::User(user_id)).await?;
    // Always lock the user's cart first, then the guest's, so concurrent merges can't deadlock.
    lock_cart(&mut tx, cart_id).await?;

    let mut outcome = None;
    if let Some(token) = guest_token {
        let guest_id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM carts WHERE token = $1 AND user_id IS NULL FOR UPDATE",
        )
        .bind(token)
        .fetch_optional(&mut *tx)
        .await?;

        // No guest cart means it was already merged (or never existed): nothing to do.
        if let Some(guest_id) = guest_id {
            let user_items = items_of(&mut tx, cart_id).await?;
            let guest_items = items_of(&mut tx, guest_id).await?;

            let (merged, dropped) = merge_lines(user_items, guest_items);
            let lines = merged.len();
            let (variants, quantities): (Vec<Uuid>, Vec<i32>) = merged.into_iter().unzip();

            sqlx::query(
                "INSERT INTO cart_items (cart_id, variant_id, quantity)
                 SELECT $1::uuid, v, q FROM UNNEST($2::uuid[], $3::int[]) AS t(v, q)
                 ON CONFLICT (cart_id, variant_id) DO UPDATE SET quantity = EXCLUDED.quantity",
            )
            .bind(cart_id)
            .bind(&variants)
            .bind(&quantities)
            .execute(&mut *tx)
            .await?;
            sqlx::query("DELETE FROM carts WHERE id = $1") // items cascade
                .bind(guest_id)
                .execute(&mut *tx)
                .await?;
            touch(&mut tx, cart_id).await?;
            outcome = Some((lines, dropped));
        }
    }
    tx.commit().await?;

    if let Some((lines, dropped)) = outcome {
        tracing::info!(user_id = %user_id, lines, dropped, "guest cart merged into user cart");
    }
    load_view(db, cart_id, None).await
}

/// Used by the cleanup job. Returns how many carts were deleted.
pub async fn delete_stale_guest_carts(db: &PgPool) -> AppResult<u64> {
    let res = sqlx::query(
        "DELETE FROM carts WHERE user_id IS NULL AND updated_at < now() - interval '30 days'",
    )
    .execute(db)
    .await?;
    Ok(res.rows_affected())
}

// ---------- private helpers ----------

fn validate_qty(q: i32) -> AppResult<()> {
    if !(1..=MAX_QTY).contains(&q) {
        return Err(AppError::Validation(format!(
            "quantity must be between 1 and {MAX_QTY}"
        )));
    }
    Ok(())
}

pub(crate) async fn find_cart(conn: &mut PgConnection, owner: Owner) -> AppResult<Option<CartRef>> {
    let row: Option<(Uuid, Uuid)> = match owner {
        Owner::User(uid) => {
            sqlx::query_as("SELECT id, token FROM carts WHERE user_id = $1")
                .bind(uid)
                .fetch_optional(conn)
                .await?
        }
        Owner::Guest(Some(token)) => {
            // `user_id IS NULL` is the security-critical part: a user's cart token must never work here.
            sqlx::query_as("SELECT id, token FROM carts WHERE token = $1 AND user_id IS NULL")
                .bind(token)
                .fetch_optional(conn)
                .await?
        }
        Owner::Guest(None) => None,
    };
    let is_guest = matches!(owner, Owner::Guest(_));
    Ok(row.map(|(id, token)| (id, is_guest.then_some(token))))
}

async fn find_or_create_cart(conn: &mut PgConnection, owner: Owner) -> AppResult<CartRef> {
    if let Some(found) = find_cart(&mut *conn, owner).await? {
        return Ok(found);
    }
    match owner {
        Owner::User(uid) => {
            // ON CONFLICT covers two simultaneous first-adds by the same user.
            let (id,): (Uuid,) = sqlx::query_as(
                "INSERT INTO carts (user_id) VALUES ($1)
                 ON CONFLICT (user_id) WHERE user_id IS NOT NULL
                 DO UPDATE SET updated_at = now()
                 RETURNING id",
            )
            .bind(uid)
            .fetch_one(conn)
            .await?;
            Ok((id, None))
        }
        Owner::Guest(_) => {
            let (id, token): (Uuid, Uuid) =
                sqlx::query_as("INSERT INTO carts DEFAULT VALUES RETURNING id, token")
                    .fetch_one(conn)
                    .await?;
            Ok((id, Some(token)))
        }
    }
}

pub async fn lock_cart(conn: &mut PgConnection, cart_id: Uuid) -> AppResult<()> {
    sqlx::query("SELECT id FROM carts WHERE id = $1 FOR UPDATE")
        .bind(cart_id)
        .fetch_one(conn)
        .await?;
    Ok(())
}

async fn touch(conn: &mut PgConnection, cart_id: Uuid) -> AppResult<()> {
    sqlx::query("UPDATE carts SET updated_at = now() WHERE id = $1")
        .bind(cart_id)
        .execute(conn)
        .await?;
    Ok(())
}

async fn items_of(conn: &mut PgConnection, cart_id: Uuid) -> AppResult<Vec<(Uuid, i32)>> {
    Ok(
        sqlx::query_as("SELECT variant_id, quantity FROM cart_items WHERE cart_id = $1")
            .bind(cart_id)
            .fetch_all(conn)
            .await?,
    )
}

async fn load_view(db: &PgPool, cart_id: Uuid, cart_token: Option<Uuid>) -> AppResult<CartView> {
    let items = sqlx::query_as::<_, CartLine>(
        "SELECT ci.variant_id, p.id AS product_id, p.name AS product_name, p.slug AS product_slug,
                v.name AS variant_name, v.sku, v.price_cents AS unit_price_cents, ci.quantity,
                (v.price_cents * ci.quantity)::bigint AS line_total_cents,
                GREATEST(v.stock_on_hand - COALESCE((
                    SELECT SUM(r.quantity) FROM stock_reservations r
                    WHERE r.variant_id = v.id AND r.status = 'active' AND r.expires_at > now()
                ), 0), 0)::int AS available,
                (v.is_active AND p.is_active) AS purchasable,
                (SELECT i.url FROM product_images i WHERE i.product_id = p.id
                 ORDER BY i.position LIMIT 1) AS image_url
         FROM cart_items ci
         JOIN product_variants v ON v.id = ci.variant_id
         JOIN products p ON p.id = v.product_id
         WHERE ci.cart_id = $1
         ORDER BY p.name, v.price_cents",
    )
    .bind(cart_id)
    .fetch_all(db)
    .await?;

    let subtotal_cents: i64 = items
        .iter()
        .filter(|l| l.purchasable)
        .map(|l| l.line_total_cents)
        .sum();
    let item_count: i32 = items.iter().map(|l| l.quantity).sum();
    let has_issues = items
        .iter()
        .any(|l| !l.purchasable || l.quantity > l.available);
    Ok(CartView {
        cart_token,
        items,
        item_count,
        subtotal_cents,
        has_issues,
    })
}

/// Pure logic, so it is unit-tested without a database.
fn merge_lines(user: Vec<(Uuid, i32)>, guest: Vec<(Uuid, i32)>) -> (HashMap<Uuid, i32>, usize) {
    let mut merged: HashMap<Uuid, i32> = user.into_iter().collect();
    let mut dropped = 0;
    for (variant, qty) in guest {
        if let Some(existing) = merged.get_mut(&variant) {
            *existing = (*existing + qty).min(MAX_QTY);
        } else if (merged.len() as i64) < MAX_LINES {
            merged.insert(variant, qty.min(MAX_QTY));
        } else {
            dropped += 1;
        }
    }
    (merged, dropped)
}

/// Empties a cart after a successful checkout (the cart row itself stays).
pub(crate) async fn clear_items(conn: &mut PgConnection, cart_id: Uuid) -> AppResult<()> {
    sqlx::query("DELETE FROM cart_items WHERE cart_id = $1")
        .bind(cart_id)
        .execute(&mut *conn)
        .await?;
    touch(conn, cart_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_sums_and_caps_quantities() {
        let v = Uuid::new_v4();
        let (m, dropped) = merge_lines(vec![(v, 15)], vec![(v, 10)]);
        assert_eq!((m[&v], dropped), (MAX_QTY, 0));
    }

    #[test]
    fn merge_drops_lines_beyond_the_cap() {
        let user: Vec<_> = (0..50).map(|_| (Uuid::new_v4(), 1)).collect();
        let extra = Uuid::new_v4();
        let (m, dropped) = merge_lines(user, vec![(extra, 1)]);
        assert_eq!((m.len(), dropped), (50, 1));
        assert!(!m.contains_key(&extra));
    }
}

