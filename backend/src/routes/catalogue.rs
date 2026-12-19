use crate::{
    error::{AppError, AppResult},
    models::catalogue::{Category, Product, ProductImage, ProductSummary, PublicVariant},
    pagination::{Page, clamp, like_pattern},
    state::AppState,
};
use axum::{
    Json,
    extract::{Path, Query, State},
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, QueryBuilder};

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Newest,
    PriceAsc,
    PriceDesc,
}

impl Sort {
    /// Whitelist: user input selects a variant, never becomes SQL text.
    fn order_by(self) -> &'static str {
        match self {
            Sort::Newest => "p.created_at DESC, p.id",
            Sort::PriceAsc => "MIN(v.price_cents), p.id",
            Sort::PriceDesc => "MIN(v.price_cents) DESC, p.id",
        }
    }
}

#[derive(Deserialize)]
pub struct ListParams {
    q: Option<String>,
    category: Option<String>, // category slug
    min_price_cents: Option<i64>,
    max_price_cents: Option<i64>,
    in_stock: Option<bool>,
    #[serde(default)]
    sort: Sort,
    page: Option<i64>,
    per_page: Option<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Public,
    Admin,
}

fn push_listing(qb: &mut QueryBuilder<Postgres>, p: &ListParams, scope: Scope) {
    qb.push(
        "SELECT p.id, p.name, p.slug, p.category_id, p.is_active,
                COALESCE(MIN(v.price_cents), 0)::bigint AS min_price_cents,
                COALESCE(MAX(v.price_cents), 0)::bigint AS max_price_cents,
                COALESCE(SUM(GREATEST(v.stock_on_hand - r.reserved, 0)), 0)::bigint AS available,
                (SELECT i.url FROM product_images i WHERE i.product_id = p.id
                 ORDER BY i.position LIMIT 1) AS image_url
         FROM products p ",
    );
    match scope {
        Scope::Public => qb.push("JOIN product_variants v ON v.product_id = p.id AND v.is_active "),
        Scope::Admin => qb.push("LEFT JOIN product_variants v ON v.product_id = p.id "),
    };
    qb.push(
        "LEFT JOIN LATERAL (
             SELECT COALESCE(SUM(sr.quantity), 0) AS reserved
             FROM stock_reservations sr
             WHERE sr.variant_id = v.id AND sr.status = 'active' AND sr.expires_at > now()
         ) r ON TRUE
         WHERE TRUE",
    );
    if scope == Scope::Public {
        qb.push(" AND p.is_active");
    }
    if let Some(q) = p.q.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
        let end = q.char_indices().nth(100).map_or(q.len(), |(i, _)| i); // cap at 100 chars
        let q = &q[..end];
        // Full-text for real words; ILIKE so "sod" still finds "Soda".
        qb.push(" AND (p.search @@ websearch_to_tsquery('english', ")
            .push_bind(q.to_string())
            .push(") OR p.name ILIKE ")
            .push_bind(like_pattern(q))
            .push(")");
    }
    if let Some(slug) = &p.category {
        qb.push(" AND p.category_id = (SELECT id FROM categories WHERE slug = ")
            .push_bind(slug.clone())
            .push(")");
    }
    qb.push(" GROUP BY p.id HAVING TRUE"); // HAVING TRUE lets every filter below start with AND
    if let Some(min) = p.min_price_cents {
        qb.push(" AND MAX(v.price_cents) >= ").push_bind(min);
    }
    if let Some(max) = p.max_price_cents {
        qb.push(" AND MIN(v.price_cents) <= ").push_bind(max);
    }
    if p.in_stock == Some(true) {
        qb.push(" AND SUM(GREATEST(v.stock_on_hand - r.reserved, 0)) > 0");
    }
}

pub async fn run_listing(
    db: &PgPool,
    p: &ListParams,
    scope: Scope,
) -> AppResult<Page<ProductSummary>> {
    let (page, per_page) = clamp(p.page, p.per_page);

    let mut count = QueryBuilder::new("SELECT COUNT(*) FROM (");
    push_listing(&mut count, p, scope);
    count.push(") t");
    let (total,): (i64,) = count.build_query_as().fetch_one(db).await?;

    let mut list = QueryBuilder::new("");
    push_listing(&mut list, p, scope);
    list.push(" ORDER BY ")
        .push(p.sort.order_by())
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

pub async fn list_products(
    State(state): State<AppState>,
    Query(p): Query<ListParams>,
) -> AppResult<Json<Page<ProductSummary>>> {
    Ok(Json(run_listing(&state.db, &p, Scope::Public).await?))
}

#[derive(Serialize)]
pub struct PublicProductDetail {
    #[serde(flatten)]
    product: Product,
    variants: Vec<PublicVariant>,
    images: Vec<ProductImage>,
}

pub async fn get_product(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> AppResult<Json<PublicProductDetail>> {
    let product =
        sqlx::query_as::<_, Product>("SELECT * FROM products WHERE slug = $1 AND is_active")
            .bind(&slug)
            .fetch_optional(&state.db)
            .await?
            .ok_or(AppError::NotFound("product"))?;

    let variants = sqlx::query_as::<_, PublicVariant>(
        "SELECT v.id, v.sku, v.name, v.price_cents,
                GREATEST(v.stock_on_hand - COALESCE((
                    SELECT SUM(r.quantity) FROM stock_reservations r
                    WHERE r.variant_id = v.id AND r.status = 'active' AND r.expires_at > now()
                ), 0), 0)::int AS available
         FROM product_variants v
         WHERE v.product_id = $1 AND v.is_active
         ORDER BY v.price_cents",
    )
    .bind(product.id)
    .fetch_all(&state.db)
    .await?;

    let images = sqlx::query_as::<_, ProductImage>(
        "SELECT * FROM product_images WHERE product_id = $1 ORDER BY position",
    )
    .bind(product.id)
    .fetch_all(&state.db)
    .await?;

    Ok(Json(PublicProductDetail {
        product,
        variants,
        images,
    }))
}

pub async fn list_categories(State(state): State<AppState>) -> AppResult<Json<Vec<Category>>> {
    let cats = sqlx::query_as::<_, Category>("SELECT * FROM categories ORDER BY name")
        .fetch_all(&state.db)
        .await?;
    Ok(Json(cats))
}
