use crate::{
    error::AppResult,
    models::catalogue::{Category, Product, ProductImage, ProductVariant},
};
use sqlx::PgConnection;
use uuid::Uuid;

pub async fn insert_product(
    conn: &mut PgConnection,
    category_id: Option<Uuid>,
    name: &str,
    slug: &str,
    description: &Option<String>,
) -> Result<Product, sqlx::Error> {
    sqlx::query_as::<_, Product>(
        "INSERT INTO products (category_id, name, slug, description)
         VALUES ($1, $2, $3, $4) RETURNING *",
    )
    .bind(category_id)
    .bind(name)
    .bind(slug)
    .bind(description)
    .fetch_one(&mut *conn)
    .await
}

pub async fn insert_variant(
    conn: &mut PgConnection,
    product_id: Uuid,
    sku: &str,
    name: &str,
    price_cents: i64,
    stock_on_hand: i32,
) -> Result<ProductVariant, sqlx::Error> {
    sqlx::query_as::<_, ProductVariant>(
        "INSERT INTO product_variants (product_id, sku, name, price_cents, stock_on_hand)
         VALUES ($1, $2, $3, $4, $5) RETURNING *",
    )
    .bind(product_id)
    .bind(sku)
    .bind(name)
    .bind(price_cents)
    .bind(stock_on_hand)
    .fetch_one(&mut *conn)
    .await
}

pub async fn insert_image(
    conn: &mut PgConnection,
    product_id: Uuid,
    url: &str,
    position: i32,
) -> AppResult<ProductImage> {
    Ok(sqlx::query_as::<_, ProductImage>(
        "INSERT INTO product_images (product_id, url, position) VALUES ($1, $2, $3) RETURNING *",
    )
    .bind(product_id)
    .bind(url)
    .bind(position)
    .fetch_one(&mut *conn)
    .await?)
}

pub async fn product_for_update(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<Product>> {
    Ok(
        sqlx::query_as::<_, Product>("SELECT * FROM products WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?,
    )
}

pub async fn update_product(
    conn: &mut PgConnection,
    id: Uuid,
    category_id: Option<Uuid>,
    name: &Option<String>,
    description: &Option<String>,
    is_active: Option<bool>,
) -> AppResult<Product> {
    Ok(sqlx::query_as::<_, Product>(
        "UPDATE products SET
            category_id = COALESCE($2, category_id),
            name        = COALESCE($3, name),
            description = CASE WHEN $4::text IS NULL THEN description ELSE NULLIF($4, '') END,
            is_active   = COALESCE($5, is_active),
            updated_at  = now()
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(category_id)
    .bind(name)
    .bind(description)
    .bind(is_active)
    .fetch_one(&mut *conn)
    .await?)
}

pub async fn deactivate_product(conn: &mut PgConnection, id: Uuid) -> AppResult<bool> {
    Ok(sqlx::query(
        "UPDATE products SET is_active = FALSE, updated_at = now() WHERE id = $1 AND is_active",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?
    .rows_affected()
        != 0)
}

pub async fn product_exists(conn: &mut PgConnection, id: Uuid) -> AppResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM products WHERE id = $1)")
            .bind(id)
            .fetch_one(&mut *conn)
            .await?,
    )
}

pub async fn lock_product(conn: &mut PgConnection, id: Uuid) -> AppResult<bool> {
    let locked: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM products WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(locked.is_some())
}

pub async fn variant_count(conn: &mut PgConnection, product_id: Uuid) -> AppResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM product_variants WHERE product_id = $1")
            .bind(product_id)
            .fetch_one(&mut *conn)
            .await?,
    )
}

pub async fn variant_for_update(
    conn: &mut PgConnection,
    id: Uuid,
) -> AppResult<Option<ProductVariant>> {
    Ok(sqlx::query_as::<_, ProductVariant>(
        "SELECT * FROM product_variants WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?)
}

pub async fn update_variant(
    conn: &mut PgConnection,
    id: Uuid,
    name: &Option<String>,
    price_cents: Option<i64>,
    is_active: Option<bool>,
) -> Result<ProductVariant, sqlx::Error> {
    sqlx::query_as::<_, ProductVariant>(
        "UPDATE product_variants SET
            name        = COALESCE($2, name),
            price_cents = COALESCE($3, price_cents),
            is_active   = COALESCE($4, is_active)
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(name)
    .bind(price_cents)
    .bind(is_active)
    .fetch_one(&mut *conn)
    .await
}

pub async fn stock_for_update(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<i32>> {
    Ok(
        sqlx::query_scalar("SELECT stock_on_hand FROM product_variants WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?,
    )
}

pub async fn reserved_stock(conn: &mut PgConnection, id: Uuid) -> AppResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(SUM(quantity), 0)::bigint FROM stock_reservations
         WHERE variant_id = $1 AND status = 'active' AND expires_at > now()",
    )
    .bind(id)
    .fetch_one(&mut *conn)
    .await?)
}

pub async fn set_stock(conn: &mut PgConnection, id: Uuid, stock: i32) -> AppResult<()> {
    sqlx::query("UPDATE product_variants SET stock_on_hand = $2 WHERE id = $1")
        .bind(id)
        .bind(stock)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn image_count(conn: &mut PgConnection, product_id: Uuid) -> AppResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM product_images WHERE product_id = $1")
            .bind(product_id)
            .fetch_one(&mut *conn)
            .await?,
    )
}

pub async fn insert_image_next(
    conn: &mut PgConnection,
    product_id: Uuid,
    url: &str,
) -> AppResult<ProductImage> {
    Ok(sqlx::query_as::<_, ProductImage>(
        "INSERT INTO product_images (product_id, url, position)
         VALUES ($1, $2, (SELECT COALESCE(MAX(position) + 1, 0) FROM product_images WHERE product_id = $1))
         RETURNING *",
    )
    .bind(product_id)
    .bind(url)
    .fetch_one(&mut *conn)
    .await?)
}

pub async fn delete_image(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("DELETE FROM product_images WHERE id = $1 RETURNING product_id")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?,
    )
}

pub async fn insert_category(
    conn: &mut PgConnection,
    parent_id: Option<Uuid>,
    name: &str,
    slug: &str,
) -> Result<Category, sqlx::Error> {
    sqlx::query_as::<_, Category>(
        "INSERT INTO categories (parent_id, name, slug) VALUES ($1, $2, $3) RETURNING *",
    )
    .bind(parent_id)
    .bind(name)
    .bind(slug)
    .fetch_one(&mut *conn)
    .await
}

pub async fn category_cycle(
    conn: &mut PgConnection,
    parent_id: Uuid,
    category_id: Uuid,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "WITH RECURSIVE up AS (
             SELECT id, parent_id FROM categories WHERE id = $1
             UNION ALL
             SELECT c.id, c.parent_id FROM categories c JOIN up ON c.id = up.parent_id
         ) SELECT EXISTS(SELECT 1 FROM up WHERE id = $2)",
    )
    .bind(parent_id)
    .bind(category_id)
    .fetch_one(&mut *conn)
    .await?)
}

pub async fn update_category(
    conn: &mut PgConnection,
    id: Uuid,
    name: &Option<String>,
    parent_id: Option<Uuid>,
) -> AppResult<Option<Category>> {
    Ok(sqlx::query_as::<_, Category>(
        "UPDATE categories SET name = COALESCE($2, name), parent_id = COALESCE($3, parent_id)
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(name)
    .bind(parent_id)
    .fetch_optional(&mut *conn)
    .await?)
}
