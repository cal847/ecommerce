use crate::{
    error::{AppError, AppResult},
    models::catalogue::{
        Category, Product, ProductDetail, ProductImage, ProductSummary, ProductVariant,
        PublicVariant,
    },
    pagination::{Page, clamp, like_pattern},
};
use sqlx::{PgConnection, PgPool, Postgres, QueryBuilder};
use uuid::Uuid;

#[allow(clippy::too_many_arguments)] 
pub async fn list_products(
    db: &PgPool,
    query: Option<&str>,
    category: Option<&str>,
    min_price_cents: Option<i64>,
    max_price_cents: Option<i64>,
    in_stock: Option<bool>,
    sort_order: &str,
    page: Option<i64>,
    per_page: Option<i64>,
    public: bool,
) -> AppResult<Page<ProductSummary>> {
    let (page, per_page) = clamp(page, per_page);
    let mut count = QueryBuilder::new("SELECT COUNT(*) FROM (");
    push_listing(
        &mut count,
        query,
        category,
        min_price_cents,
        max_price_cents,
        in_stock,
        public,
    );
    count.push(") t");
    let (total,): (i64,) = count.build_query_as().fetch_one(db).await?;

    let mut list = QueryBuilder::new("");
    push_listing(
        &mut list,
        query,
        category,
        min_price_cents,
        max_price_cents,
        in_stock,
        public,
    );
    list.push(" ORDER BY ")
        .push(sort_order)
        .push(" LIMIT ")
        .push_bind(per_page)
        .push(" OFFSET ")
        .push_bind((page - 1) * per_page);
    let items = list
        .build_query_as::<ProductSummary>()
        .fetch_all(db)
        .await?;
    Ok(Page {
        items,
        page,
        per_page,
        total,
    })
}

fn push_listing(
    qb: &mut QueryBuilder<Postgres>,
    query: Option<&str>,
    category: Option<&str>,
    min_price_cents: Option<i64>,
    max_price_cents: Option<i64>,
    in_stock: Option<bool>,
    public: bool,
) {
    qb.push(
        "SELECT p.id, p.name, p.slug, p.category_id, p.is_active,
                COALESCE(MIN(v.price_cents), 0)::bigint AS min_price_cents,
                COALESCE(MAX(v.price_cents), 0)::bigint AS max_price_cents,
                COALESCE(SUM(GREATEST(v.stock_on_hand - r.reserved, 0)), 0)::bigint AS available,
                (SELECT i.url FROM product_images i WHERE i.product_id = p.id
                 ORDER BY i.position LIMIT 1) AS image_url
         FROM products p ",
    );
    if public {
        qb.push("JOIN product_variants v ON v.product_id = p.id AND v.is_active ");
    } else {
        qb.push("LEFT JOIN product_variants v ON v.product_id = p.id ");
    }
    qb.push(
        "LEFT JOIN LATERAL (
             SELECT COALESCE(SUM(sr.quantity), 0) AS reserved
             FROM stock_reservations sr
             WHERE sr.variant_id = v.id AND sr.status = 'active' AND sr.expires_at > now()
         ) r ON TRUE
         WHERE TRUE",
    );
    if public {
        qb.push(" AND p.is_active");
    }
    if let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) {
        let end = q.char_indices().nth(100).map_or(q.len(), |(i, _)| i);
        let q = &q[..end];
        qb.push(" AND (p.search @@ websearch_to_tsquery('english', ")
            .push_bind(q.to_string())
            .push(") OR p.name ILIKE ")
            .push_bind(like_pattern(q))
            .push(")");
    }
    if let Some(slug) = category {
        qb.push(" AND p.category_id = (SELECT id FROM categories WHERE slug = ")
            .push_bind(slug.to_string())
            .push(")");
    }
    qb.push(" GROUP BY p.id HAVING TRUE");
    if let Some(min) = min_price_cents {
        qb.push(" AND MAX(v.price_cents) >= ").push_bind(min);
    }
    if let Some(max) = max_price_cents {
        qb.push(" AND MIN(v.price_cents) <= ").push_bind(max);
    }
    if in_stock == Some(true) {
        qb.push(" AND SUM(GREATEST(v.stock_on_hand - r.reserved, 0)) > 0");
    }
}

pub async fn find_public_product(db: &PgPool, slug: &str) -> AppResult<Option<Product>> {
    Ok(
        sqlx::query_as::<_, Product>("SELECT * FROM products WHERE slug = $1 AND is_active")
            .bind(slug)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn list_public_variants(db: &PgPool, product_id: Uuid) -> AppResult<Vec<PublicVariant>> {
    Ok(sqlx::query_as::<_, PublicVariant>(
        "SELECT v.id, v.sku, v.name, v.price_cents,
                GREATEST(v.stock_on_hand - COALESCE((
                    SELECT SUM(r.quantity) FROM stock_reservations r
                    WHERE r.variant_id = v.id AND r.status = 'active' AND r.expires_at > now()
                ), 0), 0)::int AS available
         FROM product_variants v
         WHERE v.product_id = $1 AND v.is_active
         ORDER BY v.price_cents",
    )
    .bind(product_id)
    .fetch_all(db)
    .await?)
}

pub async fn list_product_images(db: &PgPool, product_id: Uuid) -> AppResult<Vec<ProductImage>> {
    Ok(sqlx::query_as::<_, ProductImage>(
        "SELECT * FROM product_images WHERE product_id = $1 ORDER BY position",
    )
    .bind(product_id)
    .fetch_all(db)
    .await?)
}

pub async fn list_categories(db: &PgPool) -> AppResult<Vec<Category>> {
    Ok(
        sqlx::query_as::<_, Category>("SELECT * FROM categories ORDER BY name")
            .fetch_all(db)
            .await?,
    )
}

pub async fn category_exists<'e>(db: impl sqlx::PgExecutor<'e>, id: Uuid) -> AppResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM categories WHERE id = $1)")
            .bind(id)
            .fetch_one(db)
            .await?,
    )
}

pub async fn unique_slug(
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

pub async fn admin_detail(db: &PgPool, id: Uuid) -> AppResult<ProductDetail> {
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
    let images = list_product_images(db, id).await?;
    Ok(ProductDetail {
        product,
        variants,
        images,
    })
}
