use crate::{error::AppResult, models::cart::CartLine};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

pub async fn is_sellable(conn: &mut PgConnection, variant_id: Uuid) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM product_variants v JOIN products p ON p.id = v.product_id
                       WHERE v.id = $1 AND v.is_active AND p.is_active)",
    )
    .bind(variant_id)
    .fetch_one(&mut *conn)
    .await?)
}

pub async fn quantity(
    conn: &mut PgConnection,
    cart_id: Uuid,
    variant_id: Uuid,
) -> AppResult<Option<i32>> {
    Ok(
        sqlx::query_scalar(
            "SELECT quantity FROM cart_items WHERE cart_id = $1 AND variant_id = $2",
        )
        .bind(cart_id)
        .bind(variant_id)
        .fetch_optional(&mut *conn)
        .await?,
    )
}

pub async fn line_count(conn: &mut PgConnection, cart_id: Uuid) -> AppResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM cart_items WHERE cart_id = $1")
            .bind(cart_id)
            .fetch_one(&mut *conn)
            .await?,
    )
}

pub async fn upsert_item(
    conn: &mut PgConnection,
    cart_id: Uuid,
    variant_id: Uuid,
    quantity: i32,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO cart_items (cart_id, variant_id, quantity) VALUES ($1, $2, $3)
         ON CONFLICT (cart_id, variant_id) DO UPDATE SET quantity = EXCLUDED.quantity",
    )
    .bind(cart_id)
    .bind(variant_id)
    .bind(quantity)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn set_quantity(
    conn: &mut PgConnection,
    cart_id: Uuid,
    variant_id: Uuid,
    quantity: i32,
) -> AppResult<bool> {
    let rows =
        sqlx::query("UPDATE cart_items SET quantity = $3 WHERE cart_id = $1 AND variant_id = $2")
            .bind(cart_id)
            .bind(variant_id)
            .bind(quantity)
            .execute(&mut *conn)
            .await?
            .rows_affected();
    Ok(rows != 0)
}

pub async fn remove_item(
    conn: &mut PgConnection,
    cart_id: Uuid,
    variant_id: Uuid,
) -> AppResult<()> {
    sqlx::query("DELETE FROM cart_items WHERE cart_id = $1 AND variant_id = $2")
        .bind(cart_id)
        .bind(variant_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn guest_cart_for_update(
    conn: &mut PgConnection,
    token: Uuid,
) -> AppResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM carts WHERE token = $1 AND user_id IS NULL FOR UPDATE")
            .bind(token)
            .fetch_optional(&mut *conn)
            .await?,
    )
}

pub async fn merge_items(
    conn: &mut PgConnection,
    cart_id: Uuid,
    variants: &[Uuid],
    quantities: &[i32],
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO cart_items (cart_id, variant_id, quantity)
         SELECT $1::uuid, v, q FROM UNNEST($2::uuid[], $3::int[]) AS t(v, q)
         ON CONFLICT (cart_id, variant_id) DO UPDATE SET quantity = EXCLUDED.quantity",
    )
    .bind(cart_id)
    .bind(variants)
    .bind(quantities)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn delete_cart(conn: &mut PgConnection, id: Uuid) -> AppResult<()> {
    sqlx::query("DELETE FROM carts WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn delete_stale_guest_carts(db: &PgPool) -> AppResult<u64> {
    Ok(sqlx::query(
        "DELETE FROM carts WHERE user_id IS NULL AND updated_at < now() - interval '30 days'",
    )
    .execute(db)
    .await?
    .rows_affected())
}

pub async fn find_user_cart(
    conn: &mut PgConnection,
    user_id: Uuid,
) -> AppResult<Option<(Uuid, Uuid)>> {
    Ok(
        sqlx::query_as("SELECT id, token FROM carts WHERE user_id = $1")
            .bind(user_id)
            .fetch_optional(&mut *conn)
            .await?,
    )
}

pub async fn find_guest_cart(
    conn: &mut PgConnection,
    token: Uuid,
) -> AppResult<Option<(Uuid, Uuid)>> {
    Ok(
        sqlx::query_as("SELECT id, token FROM carts WHERE token = $1 AND user_id IS NULL")
            .bind(token)
            .fetch_optional(&mut *conn)
            .await?,
    )
}

pub async fn create_user_cart(conn: &mut PgConnection, user_id: Uuid) -> AppResult<Uuid> {
    let (id,): (Uuid,) = sqlx::query_as(
        "INSERT INTO carts (user_id) VALUES ($1)
         ON CONFLICT (user_id) WHERE user_id IS NOT NULL
         DO UPDATE SET updated_at = now()
         RETURNING id",
    )
    .bind(user_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(id)
}

pub async fn create_guest_cart(conn: &mut PgConnection) -> AppResult<(Uuid, Uuid)> {
    Ok(
        sqlx::query_as("INSERT INTO carts DEFAULT VALUES RETURNING id, token")
            .fetch_one(&mut *conn)
            .await?,
    )
}

pub async fn lock_cart(conn: &mut PgConnection, cart_id: Uuid) -> AppResult<()> {
    sqlx::query("SELECT id FROM carts WHERE id = $1 FOR UPDATE")
        .bind(cart_id)
        .fetch_one(&mut *conn)
        .await?;
    Ok(())
}

pub async fn touch_cart(conn: &mut PgConnection, cart_id: Uuid) -> AppResult<()> {
    sqlx::query("UPDATE carts SET updated_at = now() WHERE id = $1")
        .bind(cart_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn items_of(conn: &mut PgConnection, cart_id: Uuid) -> AppResult<Vec<(Uuid, i32)>> {
    Ok(
        sqlx::query_as("SELECT variant_id, quantity FROM cart_items WHERE cart_id = $1")
            .bind(cart_id)
            .fetch_all(&mut *conn)
            .await?,
    )
}

pub async fn lines(db: &PgPool, cart_id: Uuid) -> AppResult<Vec<CartLine>> {
    Ok(sqlx::query_as::<_, CartLine>(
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
    .await?)
}

pub async fn clear_items(conn: &mut PgConnection, cart_id: Uuid) -> AppResult<()> {
    sqlx::query("DELETE FROM cart_items WHERE cart_id = $1")
        .bind(cart_id)
        .execute(&mut *conn)
        .await?;
    touch_cart(conn, cart_id).await
}
