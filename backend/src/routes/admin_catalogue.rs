use super::catalogue::{ListParams, Scope, run_listing};
use crate::{
    audit,
    auth::extractor::AdminUser,
    error::{AppError, AppResult},
    models::catalogue::*,
    pagination::Page,
    state::AppState,
    validator::validate_shillings,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{delete, get, patch, post},
};
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/products", get(admin_list).post(create_product))
        .route(
            "/products/{id}",
            get(admin_get)
                .patch(update_product)
                .delete(deactivate_product),
        )
        .route("/products/{id}/variants", post(add_variant))
        .route("/products/{id}/images", post(add_image))
        .route("/variants/{id}", patch(update_variant))
        .route("/variants/{id}/stock", post(adjust_stock))
        .route("/images/{id}", delete(delete_image))
        .route("/categories", post(create_category))
        .route("/categories/{id}", patch(update_category))
}

// ---------- validation helpers ----------

pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() { "item".into() } else { out }
}

fn clean(field: &str, v: &str, max: usize) -> AppResult<String> {
    let v = v.trim();
    if v.is_empty() || v.chars().count() > max {
        return Err(AppError::Validation(format!(
            "{field} must be 1-{max} characters"
        )));
    }
    Ok(v.to_string())
}

// fn validate_shillings(price_cents: i64) -> AppResult<()> {
//     // M-Pesa moves whole shillings only, so we only allow whole-shilling prices.
//     if price_cents <= 0 || price_cents > 100_000_000 || price_cents % 100 != 0 {
//         return Err(AppError::Validation(
//             "price_cents must be a positive whole number of shillings (a multiple of 100)".into(),
//         ));
//     }
//     Ok(())
// }

fn validate_variant(v: &CreateVariant) -> AppResult<()> {
    let sku_ok = (1..=64).contains(&v.sku.len())
        && v.sku
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !sku_ok {
        return Err(AppError::Validation(
            "sku must be 1-64 characters: letters, digits, - or _".into(),
        ));
    }
    clean("variant name", &v.name, 100)?;
    validate_shillings(v.price_cents)?;
    if !(0..=1_000_000).contains(&v.stock_on_hand) {
        return Err(AppError::Validation(
            "stock_on_hand must be between 0 and 1,000,000".into(),
        ));
    }
    Ok(())
}

fn validate_image_url(u: &str) -> AppResult<()> {
    if !u.starts_with("https://") || u.len() > 2048 {
        return Err(AppError::Validation(
            "image URLs must be https and under 2048 characters".into(),
        ));
    }
    Ok(())
}

fn validate_description(d: &Option<String>) -> AppResult<()> {
    if d.as_ref().is_some_and(|d| d.chars().count() > 5000) {
        return Err(AppError::Validation(
            "description is too long (max 5000 characters)".into(),
        ));
    }
    Ok(())
}

async fn category_exists<'e>(db: impl sqlx::PgExecutor<'e>, id: Uuid) -> AppResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM categories WHERE id = $1)")
            .bind(id)
            .fetch_one(db)
            .await?,
    )
}

/// `table` is always a literal from our own code, never user input.
async fn unique_slug(
    conn: &mut PgConnection,
    table: &'static str,
    base: &str,
) -> AppResult<String> {
    let taken: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT EXISTS(SELECT 1 FROM {table} WHERE slug = $1)"
    )))
    .bind(base)
    .fetch_one(&mut *conn)
    .await?;
    Ok(if taken {
        format!("{base}-{}", &Uuid::new_v4().simple().to_string()[..6])
    } else {
        base.to_string()
    })
}

async fn load_detail(db: &sqlx::PgPool, id: Uuid) -> AppResult<ProductDetail> {
    let product = sqlx::query_as::<_, Product>("SELECT * FROM products WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(AppError::NotFound("product"))?;
    let variants = sqlx::query_as::<_, ProductVariant>(
        "SELECT * FROM product_variants WHERE product_id = $1 ORDER BY price_cents",
    )
    .bind(id)
    .fetch_all(db)
    .await?;
    let images = sqlx::query_as::<_, ProductImage>(
        "SELECT * FROM product_images WHERE product_id = $1 ORDER BY position",
    )
    .bind(id)
    .fetch_all(db)
    .await?;
    Ok(ProductDetail {
        product,
        variants,
        images,
    })
}

// ---------- products ----------

async fn admin_list(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(p): Query<ListParams>,
) -> AppResult<Json<Page<ProductSummary>>> {
    Ok(Json(run_listing(&state.db, &p, Scope::Admin).await?))
}

async fn admin_get(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<ProductDetail>> {
    Ok(Json(load_detail(&state.db, id).await?))
}

async fn create_product(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<CreateProduct>,
) -> AppResult<(StatusCode, Json<ProductDetail>)> {
    let name = clean("name", &req.name, 200)?;
    validate_description(&req.description)?;
    if req.variants.is_empty() || req.variants.len() > 50 {
        return Err(AppError::Validation(
            "a product needs between 1 and 50 variants".into(),
        ));
    }
    if req.image_urls.len() > 10 {
        return Err(AppError::Validation("at most 10 images per product".into()));
    }
    req.variants.iter().try_for_each(validate_variant)?;
    req.image_urls
        .iter()
        .try_for_each(|u| validate_image_url(u))?;

    let mut tx = state.db.begin().await?;

    if let Some(cid) = req.category_id
        && !category_exists(&mut *tx, cid).await?
    {
        return Err(AppError::Validation("category does not exist".into()));
    }

    let slug = unique_slug(&mut tx, "products", &slugify(&name)).await?;
    let product = sqlx::query_as::<_, Product>(
        "INSERT INTO products (category_id, name, slug, description)
         VALUES ($1, $2, $3, $4) RETURNING *",
    )
    .bind(req.category_id)
    .bind(&name)
    .bind(&slug)
    .bind(&req.description)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| AppError::on_unique(e, "a product with that name was just created, try again"))?;

    let mut variants = Vec::with_capacity(req.variants.len());
    for v in &req.variants {
        let row = sqlx::query_as::<_, ProductVariant>(
            "INSERT INTO product_variants (product_id, sku, name, price_cents, stock_on_hand)
             VALUES ($1, $2, $3, $4, $5) RETURNING *",
        )
        .bind(product.id)
        .bind(&v.sku)
        .bind(v.name.trim())
        .bind(v.price_cents)
        .bind(v.stock_on_hand)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| {
            AppError::on_unique(
                e,
                &format!("SKU '{}' or variant name is already in use", v.sku),
            )
        })?;
        variants.push(row);
    }

    let mut images = Vec::with_capacity(req.image_urls.len());
    for (pos, url) in req.image_urls.iter().enumerate() {
        images.push(
            sqlx::query_as::<_, ProductImage>(
                "INSERT INTO product_images (product_id, url, position) VALUES ($1, $2, $3) RETURNING *",
            )
            .bind(product.id).bind(url).bind(pos as i32)
            .fetch_one(&mut *tx).await?,
        );
    }

    audit::record(
        &mut *tx, Some(admin.id), "product.created", Some(("product", product.id.to_string())),
        json!({
            "name": name,
            "variants": variants.iter()
                .map(|v| json!({ "sku": v.sku, "price_cents": v.price_cents, "stock": v.stock_on_hand }))
                .collect::<Vec<_>>(),
        }),
    ).await?;
    tx.commit().await?; // any early `return Err` above drops tx, which rolls everything back

    Ok((
        StatusCode::CREATED,
        Json(ProductDetail {
            product,
            variants,
            images,
        }),
    ))
}

async fn update_product(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateProduct>,
) -> AppResult<Json<Product>> {
    let name = req
        .name
        .as_deref()
        .map(|n| clean("name", n, 200))
        .transpose()?;
    validate_description(&req.description)?;

    let mut tx = state.db.begin().await?;
    if let Some(cid) = req.category_id
        && !category_exists(&mut *tx, cid).await?
    {
        return Err(AppError::Validation("category does not exist".into()));
    }

    let old = sqlx::query_as::<_, Product>("SELECT * FROM products WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound("product"))?;

    // The slug is never changed on rename, so shared links keep working.
    let product = sqlx::query_as::<_, Product>(
        "UPDATE products SET
            category_id = COALESCE($2, category_id),
            name        = COALESCE($3, name),
            description = CASE WHEN $4::text IS NULL THEN description ELSE NULLIF($4, '') END,
            is_active   = COALESCE($5, is_active),
            updated_at  = now()
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(req.category_id)
    .bind(&name)
    .bind(&req.description)
    .bind(req.is_active)
    .fetch_one(&mut *tx)
    .await?;

    let action = match req.is_active {
        Some(false) if old.is_active => "product.deactivated",
        Some(true) if !old.is_active => "product.reactivated",
        _ => "product.updated",
    };
    audit::record(
        &mut *tx, Some(admin.id), action, Some(("product", id.to_string())),
        json!({
            "before": { "name": old.name, "category_id": old.category_id, "is_active": old.is_active },
            "after":  { "name": product.name, "category_id": product.category_id, "is_active": product.is_active },
        }),
    ).await?;
    tx.commit().await?;
    Ok(Json(product))
}

/// Soft delete: carts and order history reference products, so rows are never removed.
async fn deactivate_product(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let changed = sqlx::query(
        "UPDATE products SET is_active = FALSE, updated_at = now() WHERE id = $1 AND is_active",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed == 0 {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM products WHERE id = $1)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if !exists {
            return Err(AppError::NotFound("product"));
        }
        return Ok(StatusCode::NO_CONTENT); // already inactive: idempotent, nothing to audit
    }
    audit::record(
        &mut *tx,
        Some(admin.id),
        "product.deactivated",
        Some(("product", id.to_string())),
        json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- variants and stock ----------

async fn add_variant(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(product_id): Path<Uuid>,
    Json(req): Json<CreateVariant>,
) -> AppResult<(StatusCode, Json<ProductVariant>)> {
    validate_variant(&req)?;
    let mut tx = state.db.begin().await?;

    let locked: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM products WHERE id = $1 FOR UPDATE")
            .bind(product_id)
            .fetch_optional(&mut *tx)
            .await?;
    locked.ok_or(AppError::NotFound("product"))?;

    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM product_variants WHERE product_id = $1")
            .bind(product_id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= 50 {
        return Err(AppError::Validation(
            "a product can have at most 50 variants".into(),
        ));
    }

    let v = sqlx::query_as::<_, ProductVariant>(
        "INSERT INTO product_variants (product_id, sku, name, price_cents, stock_on_hand)
         VALUES ($1, $2, $3, $4, $5) RETURNING *",
    )
    .bind(product_id)
    .bind(&req.sku)
    .bind(req.name.trim())
    .bind(req.price_cents)
    .bind(req.stock_on_hand)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        AppError::on_unique(
            e,
            &format!("SKU '{}' or variant name is already in use", req.sku),
        )
    })?;

    audit::record(
        &mut *tx, Some(admin.id), "variant.created", Some(("variant", v.id.to_string())),
        json!({ "product_id": product_id, "sku": v.sku, "price_cents": v.price_cents, "stock": v.stock_on_hand }),
    ).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(v)))
}

async fn update_variant(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateVariant>,
) -> AppResult<Json<ProductVariant>> {
    let name = req
        .name
        .as_deref()
        .map(|n| clean("variant name", n, 100))
        .transpose()?;
    if let Some(p) = req.price_cents {
        validate_shillings(p)?;
    }

    let mut tx = state.db.begin().await?;
    let old = sqlx::query_as::<_, ProductVariant>(
        "SELECT * FROM product_variants WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::NotFound("variant"))?;

    let v = sqlx::query_as::<_, ProductVariant>(
        "UPDATE product_variants SET
            name        = COALESCE($2, name),
            price_cents = COALESCE($3, price_cents),
            is_active   = COALESCE($4, is_active)
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(&name)
    .bind(req.price_cents)
    .bind(req.is_active)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| AppError::on_unique(e, "another variant of this product already has that name"))?;

    // Existing orders keep their price snapshot, so a price change never rewrites history.
    let action = if v.price_cents != old.price_cents {
        "variant.price_changed"
    } else {
        "variant.updated"
    };
    audit::record(
        &mut *tx, Some(admin.id), action, Some(("variant", id.to_string())),
        json!({
            "before": { "name": old.name, "price_cents": old.price_cents, "is_active": old.is_active },
            "after":  { "name": v.name, "price_cents": v.price_cents, "is_active": v.is_active },
        }),
    ).await?;
    tx.commit().await?;
    Ok(Json(v))
}

async fn adjust_stock(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(variant_id): Path<Uuid>,
    Json(req): Json<AdjustStock>,
) -> AppResult<Json<serde_json::Value>> {
    let note = clean("note", req.note.as_deref().unwrap_or(""), 500)?;
    if req.delta == 0 || req.delta.abs() > 1_000_000 {
        return Err(AppError::Validation(
            "delta must be non-zero and at most 1,000,000 in size".into(),
        ));
    }
    let direction_ok = match req.reason {
        StockReason::Restock | StockReason::Return => req.delta > 0,
        StockReason::Damage => req.delta < 0,
        StockReason::Adjustment => true,
    };
    if !direction_ok {
        return Err(AppError::Validation(
            "restock/return must add stock and damage must remove it".into(),
        ));
    }

    let mut tx = state.db.begin().await?;

    // Lock the row; Phase 4's reservation code takes the same lock, so they cannot interleave.
    let on_hand: i32 =
        sqlx::query_scalar("SELECT stock_on_hand FROM product_variants WHERE id = $1 FOR UPDATE")
            .bind(variant_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(AppError::NotFound("variant"))?;

    let reserved: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(quantity), 0)::bigint FROM stock_reservations
         WHERE variant_id = $1 AND status = 'active' AND expires_at > now()",
    )
    .bind(variant_id)
    .fetch_one(&mut *tx)
    .await?;

    let new_stock = on_hand as i64 + req.delta as i64;
    if new_stock < 0 {
        return Err(AppError::Validation(format!(
            "stock cannot go below zero (currently {on_hand})"
        )));
    }
    if new_stock < reserved {
        return Err(AppError::Conflict(format!(
            "cannot reduce stock to {new_stock}: {reserved} units are held by pending orders"
        )));
    }
    if new_stock > 10_000_000 {
        return Err(AppError::Validation(
            "resulting stock is unreasonably large".into(),
        ));
    }

    sqlx::query("UPDATE product_variants SET stock_on_hand = $2 WHERE id = $1")
        .bind(variant_id)
        .bind(new_stock as i32)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut *tx, Some(admin.id), "stock.adjusted", Some(("variant", variant_id.to_string())),
        json!({ "delta": req.delta, "reason": req.reason, "note": note, "before": on_hand, "after": new_stock }),
    ).await?;
    tx.commit().await?;

    Ok(Json(
        json!({ "variant_id": variant_id, "stock_on_hand": new_stock }),
    ))
}

// ---------- images ----------

async fn add_image(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(product_id): Path<Uuid>,
    Json(req): Json<AddImage>,
) -> AppResult<(StatusCode, Json<ProductImage>)> {
    validate_image_url(&req.url)?;
    let mut tx = state.db.begin().await?;

    // Locking the product serialises concurrent uploads, so the 10-image cap holds.
    let locked: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM products WHERE id = $1 FOR UPDATE")
            .bind(product_id)
            .fetch_optional(&mut *tx)
            .await?;
    locked.ok_or(AppError::NotFound("product"))?;

    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM product_images WHERE product_id = $1")
            .bind(product_id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= 10 {
        return Err(AppError::Validation(
            "a product can have at most 10 images".into(),
        ));
    }

    let img = sqlx::query_as::<_, ProductImage>(
        "INSERT INTO product_images (product_id, url, position)
         VALUES ($1, $2, (SELECT COALESCE(MAX(position) + 1, 0) FROM product_images WHERE product_id = $1))
         RETURNING *",
    )
    .bind(product_id).bind(&req.url).fetch_one(&mut *tx).await?;

    audit::record(
        &mut *tx,
        Some(admin.id),
        "image.added",
        Some(("product", product_id.to_string())),
        json!({ "image_id": img.id }),
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(img)))
}

async fn delete_image(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let mut tx = state.db.begin().await?;
    let product_id: Uuid =
        sqlx::query_scalar("DELETE FROM product_images WHERE id = $1 RETURNING product_id")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(AppError::NotFound("image"))?;
    audit::record(
        &mut *tx,
        Some(admin.id),
        "image.removed",
        Some(("product", product_id.to_string())),
        json!({ "image_id": id }),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- categories ----------

async fn create_category(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Json(req): Json<CreateCategory>,
) -> AppResult<(StatusCode, Json<Category>)> {
    let name = clean("name", &req.name, 100)?;
    let mut tx = state.db.begin().await?;
    if let Some(pid) = req.parent_id
        && !category_exists(&mut *tx, pid).await?
    {
        return Err(AppError::Validation(
            "parent category does not exist".into(),
        ));
    }

    let slug = unique_slug(&mut tx, "categories", &slugify(&name)).await?;
    let cat = sqlx::query_as::<_, Category>(
        "INSERT INTO categories (parent_id, name, slug) VALUES ($1, $2, $3) RETURNING *",
    )
    .bind(req.parent_id)
    .bind(&name)
    .bind(&slug)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| AppError::on_unique(e, "a category with that name was just created, try again"))?;

    audit::record(
        &mut *tx,
        Some(admin.id),
        "category.created",
        Some(("category", cat.id.to_string())),
        json!({ "name": cat.name, "parent_id": cat.parent_id }),
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(cat)))
}

async fn update_category(
    State(state): State<AppState>,
    AdminUser(admin): AdminUser,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateCategory>,
) -> AppResult<Json<Category>> {
    let name = req
        .name
        .as_deref()
        .map(|n| clean("name", n, 100))
        .transpose()?;
    let mut tx = state.db.begin().await?;

    if let Some(pid) = req.parent_id
        && !category_exists(&mut *tx, pid).await?
    {
        return Err(AppError::Validation(
            "parent category does not exist".into(),
        ));

        // Walk up from the proposed parent: if we meet this category, the move creates a loop.
        let cycle: bool = sqlx::query_scalar(
            "WITH RECURSIVE up AS (
                 SELECT id, parent_id FROM categories WHERE id = $1
                 UNION ALL
                 SELECT c.id, c.parent_id FROM categories c JOIN up ON c.id = up.parent_id
             ) SELECT EXISTS(SELECT 1 FROM up WHERE id = $2)",
        )
        .bind(pid)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if cycle {
            return Err(AppError::Validation(
                "a category cannot be moved under itself or its descendants".into(),
            ));
        }
    }

    let cat = sqlx::query_as::<_, Category>(
        "UPDATE categories SET name = COALESCE($2, name), parent_id = COALESCE($3, parent_id)
         WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(&name)
    .bind(req.parent_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AppError::NotFound("category"))?;

    audit::record(
        &mut *tx,
        Some(admin.id),
        "category.updated",
        Some(("category", id.to_string())),
        json!({ "name": cat.name, "parent_id": cat.parent_id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(cat))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_cases() {
        assert_eq!(slugify("Coca-Cola 500ml!"), "coca-cola-500ml");
        assert_eq!(slugify("  Hello   World "), "hello-world");
        assert_eq!(slugify("***"), "item");
    }

    #[test]
    fn prices_must_be_whole_shillings() {
        assert!(validate_shillings(5000).is_ok());
        assert!(validate_shillings(5050).is_err());
        assert!(validate_shillings(0).is_err());
        assert!(validate_shillings(-100).is_err());
    }
}
