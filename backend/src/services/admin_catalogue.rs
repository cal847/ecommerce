use crate::{
    audit,
    error::{AppError, AppResult},
    models::catalogue::{
        AddImage, AdjustStock, Category, CreateCategory, CreateProduct, CreateVariant, Product,
        ProductDetail, ProductImage, ProductVariant, StockReason, UpdateCategory, UpdateProduct,
        UpdateVariant,
    },
    repositories,
    state::AppState,
};
use serde_json::json;
use uuid::Uuid;

pub fn slugify(value: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in value.chars() {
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

fn clean(field: &str, value: &str, max: usize) -> AppResult<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max {
        return Err(AppError::Validation(format!(
            "{field} must be 1-{max} characters"
        )));
    }
    Ok(value.to_string())
}

fn validate_price(price_cents: i64) -> AppResult<()> {
    if price_cents <= 0 || price_cents > 100_000_000 || price_cents % 100 != 0 {
        return Err(AppError::Validation(
            "price_cents must be a positive whole number of shillings (a multiple of 100)".into(),
        ));
    }
    Ok(())
}

fn validate_variant(variant: &CreateVariant) -> AppResult<()> {
    let sku_ok = (1..=64).contains(&variant.sku.len())
        && variant
            .sku
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !sku_ok {
        return Err(AppError::Validation(
            "sku must be 1-64 characters: letters, digits, - or _".into(),
        ));
    }
    clean("variant name", &variant.name, 100)?;
    validate_price(variant.price_cents)?;
    if !(0..=1_000_000).contains(&variant.stock_on_hand) {
        return Err(AppError::Validation(
            "stock_on_hand must be between 0 and 1,000,000".into(),
        ));
    }
    Ok(())
}

fn validate_image_url(url: &str) -> AppResult<()> {
    if !url.starts_with("https://") || url.len() > 2048 {
        return Err(AppError::Validation(
            "image URLs must be https and under 2048 characters".into(),
        ));
    }
    Ok(())
}

fn validate_description(description: &Option<String>) -> AppResult<()> {
    if description
        .as_ref()
        .is_some_and(|description| description.chars().count() > 5000)
    {
        return Err(AppError::Validation(
            "description is too long (max 5000 characters)".into(),
        ));
    }
    Ok(())
}

async fn require_category(conn: &mut sqlx::PgConnection, id: Uuid) -> AppResult<bool> {
    repositories::catalogue::category_exists(conn, id).await
}

pub async fn create_product(
    state: &AppState,
    admin_id: Uuid,
    req: CreateProduct,
) -> AppResult<ProductDetail> {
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
        .try_for_each(|url| validate_image_url(url))?;

    let mut tx = state.db.begin().await?;
    if let Some(category_id) = req.category_id
        && !require_category(&mut tx, category_id).await?
    {
        return Err(AppError::Validation("category does not exist".into()));
    }
    let slug = repositories::catalogue::unique_slug(&mut tx, "products", &slugify(&name)).await?;
    let product = repositories::admin_catalogue::insert_product(
        &mut tx,
        req.category_id,
        &name,
        &slug,
        &req.description,
    )
    .await
    .map_err(|error| {
        AppError::on_unique(
            error,
            "a product with that name was just created, try again",
        )
    })?;

    let mut variants = Vec::with_capacity(req.variants.len());
    for variant in &req.variants {
        let row = repositories::admin_catalogue::insert_variant(
            &mut tx,
            product.id,
            &variant.sku,
            variant.name.trim(),
            variant.price_cents,
            variant.stock_on_hand,
        )
        .await
        .map_err(|error| {
            AppError::on_unique(
                error,
                &format!("SKU '{}' or variant name is already in use", variant.sku),
            )
        })?;
        variants.push(row);
    }
    let mut images = Vec::with_capacity(req.image_urls.len());
    for (position, url) in req.image_urls.iter().enumerate() {
        images.push(
            repositories::admin_catalogue::insert_image(&mut tx, product.id, url, position as i32)
                .await?,
        );
    }
    audit::record(
        &mut *tx,
        Some(admin_id),
        "product.created",
        Some(("product", product.id.to_string())),
        json!({
            "name": name,
            "variants": variants.iter()
                .map(|variant| json!({ "sku": variant.sku, "price_cents": variant.price_cents, "stock": variant.stock_on_hand }))
                .collect::<Vec<_>>(),
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(ProductDetail {
        product,
        variants,
        images,
    })
}

pub async fn update_product(
    state: &AppState,
    admin_id: Uuid,
    id: Uuid,
    req: UpdateProduct,
) -> AppResult<Product> {
    let name = req
        .name
        .as_deref()
        .map(|name| clean("name", name, 200))
        .transpose()?;
    validate_description(&req.description)?;
    let mut tx = state.db.begin().await?;
    if let Some(category_id) = req.category_id
        && !require_category(&mut tx, category_id).await?
    {
        return Err(AppError::Validation("category does not exist".into()));
    }
    let old = repositories::admin_catalogue::product_for_update(&mut tx, id)
        .await?
        .ok_or(AppError::NotFound("product"))?;
    let product = repositories::admin_catalogue::update_product(
        &mut tx,
        id,
        req.category_id,
        &name,
        &req.description,
        req.is_active,
    )
    .await?;
    let action = match req.is_active {
        Some(false) if old.is_active => "product.deactivated",
        Some(true) if !old.is_active => "product.reactivated",
        _ => "product.updated",
    };
    audit::record(
        &mut *tx,
        Some(admin_id),
        action,
        Some(("product", id.to_string())),
        json!({
            "before": { "name": old.name, "category_id": old.category_id, "is_active": old.is_active },
            "after":  { "name": product.name, "category_id": product.category_id, "is_active": product.is_active },
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(product)
}

pub async fn deactivate_product(state: &AppState, admin_id: Uuid, id: Uuid) -> AppResult<()> {
    let mut tx = state.db.begin().await?;
    let changed = repositories::admin_catalogue::deactivate_product(&mut tx, id).await?;
    if !changed {
        if !repositories::admin_catalogue::product_exists(&mut tx, id).await? {
            return Err(AppError::NotFound("product"));
        }
        return Ok(());
    }
    audit::record(
        &mut *tx,
        Some(admin_id),
        "product.deactivated",
        Some(("product", id.to_string())),
        json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn add_variant(
    state: &AppState,
    admin_id: Uuid,
    product_id: Uuid,
    req: CreateVariant,
) -> AppResult<ProductVariant> {
    validate_variant(&req)?;
    let mut tx = state.db.begin().await?;
    if !repositories::admin_catalogue::lock_product(&mut tx, product_id).await? {
        return Err(AppError::NotFound("product"));
    }
    if repositories::admin_catalogue::variant_count(&mut tx, product_id).await? >= 50 {
        return Err(AppError::Validation(
            "a product can have at most 50 variants".into(),
        ));
    }
    let variant = repositories::admin_catalogue::insert_variant(
        &mut tx,
        product_id,
        &req.sku,
        req.name.trim(),
        req.price_cents,
        req.stock_on_hand,
    )
    .await
    .map_err(|error| {
        AppError::on_unique(
            error,
            &format!("SKU '{}' or variant name is already in use", req.sku),
        )
    })?;
    audit::record(
        &mut *tx,
        Some(admin_id),
        "variant.created",
        Some(("variant", variant.id.to_string())),
        json!({ "product_id": product_id, "sku": variant.sku, "price_cents": variant.price_cents, "stock": variant.stock_on_hand }),
    )
    .await?;
    tx.commit().await?;
    Ok(variant)
}

pub async fn update_variant(
    state: &AppState,
    admin_id: Uuid,
    id: Uuid,
    req: UpdateVariant,
) -> AppResult<ProductVariant> {
    let name = req
        .name
        .as_deref()
        .map(|name| clean("variant name", name, 100))
        .transpose()?;
    if let Some(price) = req.price_cents {
        validate_price(price)?;
    }
    let mut tx = state.db.begin().await?;
    let old = repositories::admin_catalogue::variant_for_update(&mut tx, id)
        .await?
        .ok_or(AppError::NotFound("variant"))?;
    let variant = repositories::admin_catalogue::update_variant(
        &mut tx,
        id,
        &name,
        req.price_cents,
        req.is_active,
    )
    .await
    .map_err(|error| {
        AppError::on_unique(
            error,
            "another variant of this product already has that name",
        )
    })?;
    let action = if variant.price_cents != old.price_cents {
        "variant.price_changed"
    } else {
        "variant.updated"
    };
    audit::record(
        &mut *tx,
        Some(admin_id),
        action,
        Some(("variant", id.to_string())),
        json!({
            "before": { "name": old.name, "price_cents": old.price_cents, "is_active": old.is_active },
            "after":  { "name": variant.name, "price_cents": variant.price_cents, "is_active": variant.is_active },
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(variant)
}

pub async fn adjust_stock(
    state: &AppState,
    admin_id: Uuid,
    variant_id: Uuid,
    req: AdjustStock,
) -> AppResult<i64> {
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
    let on_hand = repositories::admin_catalogue::stock_for_update(&mut tx, variant_id)
        .await?
        .ok_or(AppError::NotFound("variant"))?;
    let reserved = repositories::admin_catalogue::reserved_stock(&mut tx, variant_id).await?;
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
    repositories::admin_catalogue::set_stock(&mut tx, variant_id, new_stock as i32).await?;
    audit::record(
        &mut *tx,
        Some(admin_id),
        "stock.adjusted",
        Some(("variant", variant_id.to_string())),
        json!({ "delta": req.delta, "reason": req.reason, "note": note, "before": on_hand, "after": new_stock }),
    )
    .await?;
    tx.commit().await?;
    Ok(new_stock)
}

pub async fn add_image(
    state: &AppState,
    admin_id: Uuid,
    product_id: Uuid,
    req: AddImage,
) -> AppResult<ProductImage> {
    validate_image_url(&req.url)?;
    let mut tx = state.db.begin().await?;
    if !repositories::admin_catalogue::lock_product(&mut tx, product_id).await? {
        return Err(AppError::NotFound("product"));
    }
    if repositories::admin_catalogue::image_count(&mut tx, product_id).await? >= 10 {
        return Err(AppError::Validation(
            "a product can have at most 10 images".into(),
        ));
    }
    let image =
        repositories::admin_catalogue::insert_image_next(&mut tx, product_id, &req.url).await?;
    audit::record(
        &mut *tx,
        Some(admin_id),
        "image.added",
        Some(("product", product_id.to_string())),
        json!({ "image_id": image.id }),
    )
    .await?;
    tx.commit().await?;
    Ok(image)
}

pub async fn delete_image(state: &AppState, admin_id: Uuid, id: Uuid) -> AppResult<()> {
    let mut tx = state.db.begin().await?;
    let product_id = repositories::admin_catalogue::delete_image(&mut tx, id)
        .await?
        .ok_or(AppError::NotFound("image"))?;
    audit::record(
        &mut *tx,
        Some(admin_id),
        "image.removed",
        Some(("product", product_id.to_string())),
        json!({ "image_id": id }),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn create_category(
    state: &AppState,
    admin_id: Uuid,
    req: CreateCategory,
) -> AppResult<Category> {
    let name = clean("name", &req.name, 100)?;
    let mut tx = state.db.begin().await?;
    if let Some(parent_id) = req.parent_id
        && !require_category(&mut tx, parent_id).await?
    {
        return Err(AppError::Validation(
            "parent category does not exist".into(),
        ));
    }
    let slug = repositories::catalogue::unique_slug(&mut tx, "categories", &slugify(&name)).await?;
    let category =
        repositories::admin_catalogue::insert_category(&mut tx, req.parent_id, &name, &slug)
            .await
            .map_err(|error| {
                AppError::on_unique(
                    error,
                    "a category with that name was just created, try again",
                )
            })?;
    audit::record(
        &mut *tx,
        Some(admin_id),
        "category.created",
        Some(("category", category.id.to_string())),
        json!({ "name": category.name, "parent_id": category.parent_id }),
    )
    .await?;
    tx.commit().await?;
    Ok(category)
}

pub async fn update_category(
    state: &AppState,
    admin_id: Uuid,
    id: Uuid,
    req: UpdateCategory,
) -> AppResult<Category> {
    let name = req
        .name
        .as_deref()
        .map(|name| clean("name", name, 100))
        .transpose()?;
    let mut tx = state.db.begin().await?;
    if let Some(parent_id) = req.parent_id {
        if !require_category(&mut tx, parent_id).await? {
            return Err(AppError::Validation(
                "parent category does not exist".into(),
            ));
        }
        if repositories::admin_catalogue::category_cycle(&mut tx, parent_id, id).await? {
            return Err(AppError::Validation(
                "a category cannot be moved under itself or its descendants".into(),
            ));
        }
    }
    let category =
        repositories::admin_catalogue::update_category(&mut tx, id, &name, req.parent_id)
            .await?
            .ok_or(AppError::NotFound("category"))?;
    audit::record(
        &mut *tx,
        Some(admin_id),
        "category.updated",
        Some(("category", id.to_string())),
        json!({ "name": category.name, "parent_id": category.parent_id }),
    )
    .await?;
    tx.commit().await?;
    Ok(category)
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
        assert!(validate_price(5000).is_ok());
        assert!(validate_price(5050).is_err());
        assert!(validate_price(0).is_err());
        assert!(validate_price(-100).is_err());
    }
}
