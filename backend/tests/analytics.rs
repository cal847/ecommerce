mod common;
use axum::http::StatusCode;
use backend::models::users::UserRole;
use chrono::{DateTime, Utc};
use common::{make_product, send, user_token, uuid_at};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn at(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

/// A paid order with its `paid` history row stamped at `paid_at`.
async fn paid_order(
    pool: &PgPool,
    paid_at: DateTime<Utc>,
    fee_cents: i64,
    lines: &[(Uuid, i32)],
) -> Uuid {
    let mut items = vec![];
    let mut subtotal = 0i64;
    for (vid, qty) in lines {
        let (product, variant, sku, price): (String, String, String, i64) = sqlx::query_as(
            "SELECT p.name, v.name, v.sku, v.price_cents
             FROM product_variants v JOIN products p ON p.id = v.product_id WHERE v.id = $1",
        )
        .bind(vid)
        .fetch_one(pool)
        .await
        .unwrap();
        subtotal += price * *qty as i64;
        items.push((*vid, product, variant, sku, price, *qty));
    }
    let order: Uuid = sqlx::query_scalar(
        "INSERT INTO orders (status, customer_name, customer_phone, delivery_address,
                             subtotal_cents, delivery_fee_cents, total_cents)
         VALUES ('paid', 'Jane', '254712345678', 'Moi Avenue', $1, $2, $3) RETURNING id",
    )
    .bind(subtotal)
    .bind(fee_cents)
    .bind(subtotal + fee_cents)
    .fetch_one(pool)
    .await
    .unwrap();
    for (vid, product, variant, sku, price, qty) in items {
        sqlx::query(
            "INSERT INTO order_items (order_id, variant_id, product_name, variant_name, sku, unit_price_cents, quantity)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(order).bind(vid).bind(product).bind(variant).bind(sku).bind(price).bind(qty)
        .execute(pool).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO order_status_history (order_id, from_status, to_status, created_at)
         VALUES ($1, 'pending_payment', 'paid', $2)",
    )
    .bind(order)
    .bind(paid_at)
    .execute(pool)
    .await
    .unwrap();
    order
}

/// An order in any status that never reached `paid` (no history row).
async fn plain_order(pool: &PgPool, status: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO orders (status, customer_name, customer_phone, delivery_address,
                             subtotal_cents, delivery_fee_cents, total_cents)
         VALUES ($1::text::order_status, 'Jane', '254712345678', 'Moi Avenue', 6000, 0, 6000) RETURNING id",
    )
    .bind(status).fetch_one(pool).await.unwrap()
}

async fn product(
    pool: &PgPool,
    app: &axum::Router,
    admin: &str,
    name: &str,
    price: i64,
    stock: i32,
    sku: &str,
) -> Uuid {
    let _ = pool;
    uuid_at(&make_product(app, admin, name, price, stock, sku).await["variants"][0]["id"])
}

fn point<'a>(report: &'a Value, period: &str) -> &'a Value {
    report["points"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["period"] == period)
        .unwrap_or_else(|| panic!("no point {period}"))
}

#[sqlx::test]
async fn analytics_is_admin_only(pool: PgPool) {
    let app = common::app(pool.clone());
    let customer = user_token(&pool, UserRole::Customer).await;
    for uri in [
        "/admin/analytics/overview",
        "/admin/analytics/revenue",
        "/admin/analytics/top-products",
        "/admin/analytics/orders-by-status",
        "/admin/analytics/low-stock",
    ] {
        assert_eq!(
            send(&app, "GET", uri, None, None).await.0,
            StatusCode::UNAUTHORIZED,
            "{uri} anonymous"
        );
        assert_eq!(
            send(&app, "GET", uri, Some(&customer), None).await.0,
            StatusCode::FORBIDDEN,
            "{uri} customer"
        );
    }
}

#[sqlx::test]
async fn revenue_by_day_uses_nairobi_days_and_only_counts_paid_orders(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let soda = product(&pool, &app, &admin, "Soda", 6000, 100, "S1").await;

    // 22:30 UTC on the 10th is 01:30 on the 11th in Nairobi.
    paid_order(&pool, at("2026-03-10T22:30:00Z"), 0, &[(soda, 2)]).await; // KES 120
    paid_order(&pool, at("2026-03-11T10:00:00Z"), 2000, &[(soda, 1)]).await; // KES 60 + 20 delivery
    paid_order(&pool, at("2026-03-13T05:00:00Z"), 0, &[(soda, 1)]).await; // KES 60
    plain_order(&pool, "pending_payment").await; // never counted
    plain_order(&pool, "cancelled").await;

    let (s, r) = send(
        &app,
        "GET",
        "/admin/analytics/revenue?granularity=day&from=2026-03-10&to=2026-03-14",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["timezone"], "Africa/Nairobi");
    assert_eq!(
        r["points"].as_array().unwrap().len(),
        5,
        "empty days are included as zeros"
    );

    assert_eq!(point(&r, "2026-03-10")["orders"], 0);
    let mar11 = point(&r, "2026-03-11");
    assert_eq!(
        (
            mar11["orders"].as_i64(),
            mar11["revenue_cents"].as_i64(),
            mar11["goods_cents"].as_i64(),
            mar11["delivery_cents"].as_i64()
        ),
        (Some(2), Some(20_000), Some(18_000), Some(2_000)),
        "the 22:30 UTC order belongs to the 11th"
    );
    assert_eq!(point(&r, "2026-03-12")["revenue_cents"], 0);
    assert_eq!(point(&r, "2026-03-13")["revenue_cents"], 6_000);

    let t = &r["totals"];
    assert_eq!(
        (
            t["orders"].as_i64(),
            t["revenue_cents"].as_i64(),
            t["average_order_cents"].as_i64()
        ),
        (Some(3), Some(26_000), Some(8_666))
    );
}

#[sqlx::test]
async fn weeks_months_and_years_bucket_and_align(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let soda = product(&pool, &app, &admin, "Soda", 6000, 100, "S1").await;
    paid_order(&pool, at("2026-03-10T22:30:00Z"), 0, &[(soda, 2)]).await; // Wed 11 March (Nairobi)
    paid_order(&pool, at("2026-03-13T05:00:00Z"), 0, &[(soda, 1)]).await; // Fri 13 March

    // Week: a mid-week start rounds down to Monday 9 March, and both orders share that week.
    let (_, w) = send(
        &app,
        "GET",
        "/admin/analytics/revenue?granularity=week&from=2026-03-11&to=2026-03-15",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(w["from"], "2026-03-09");
    assert_eq!(w["points"].as_array().unwrap().len(), 1);
    assert_eq!(
        (
            w["points"][0]["orders"].as_i64(),
            w["points"][0]["revenue_cents"].as_i64()
        ),
        (Some(2), Some(18_000))
    );

    let (_, m) = send(
        &app,
        "GET",
        "/admin/analytics/revenue?granularity=month&from=2026-03-01&to=2026-04-30",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(
        (
            point(&m, "2026-03-01")["orders"].as_i64(),
            point(&m, "2026-04-01")["orders"].as_i64()
        ),
        (Some(2), Some(0))
    );

    let (_, y) = send(
        &app,
        "GET",
        "/admin/analytics/revenue?granularity=year&from=2025-06-01&to=2026-03-31",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(y["from"], "2025-01-01");
    assert_eq!(
        (
            point(&y, "2025-01-01")["orders"].as_i64(),
            point(&y, "2026-01-01")["revenue_cents"].as_i64()
        ),
        (Some(0), Some(18_000))
    );
}

#[sqlx::test]
async fn bad_ranges_are_rejected(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    for uri in [
        "/admin/analytics/revenue?granularity=day&from=2026-03-10&to=2026-03-01", // backwards
        "/admin/analytics/revenue?granularity=day&from=2020-01-01&to=2026-03-01", // too many days
        "/admin/analytics/top-products?from=2020-01-01&to=2026-03-01",
        "/admin/analytics/orders-by-status?from=2020-01-01&to=2026-03-01",
    ] {
        assert_eq!(
            send(&app, "GET", uri, Some(&admin), None).await.0,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{uri}"
        );
    }
}

#[sqlx::test]
async fn top_products_rank_by_revenue_or_units_and_ignore_unpaid_orders(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let soda = product(&pool, &app, &admin, "Soda", 6000, 1000, "S1").await;
    let water = product(&pool, &app, &admin, "Water", 5000, 1000, "W1").await;
    let juice = product(&pool, &app, &admin, "Juice", 15000, 1000, "J1").await;

    // soda 20 x 60 = 1200, water 30 x 50 = 1500, juice 9 x 150 = 1350
    paid_order(
        &pool,
        at("2026-03-05T09:00:00Z"),
        0,
        &[(soda, 20), (water, 30), (juice, 9)],
    )
    .await;
    paid_order(&pool, at("2025-12-01T09:00:00Z"), 0, &[(soda, 500)]).await; // outside the range
    let unpaid = plain_order(&pool, "cancelled").await;
    sqlx::query("INSERT INTO order_items (order_id, variant_id, product_name, variant_name, sku, unit_price_cents, quantity)
                 VALUES ($1, $2, 'Soda', 'default', 'S1', 6000, 100)")
        .bind(unpaid).bind(soda).execute(&pool).await.unwrap();

    let names = |r: &Value| -> Vec<String> {
        r["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["product_name"].as_str().unwrap().to_string())
            .collect()
    };
    let base = "/admin/analytics/top-products?from=2026-03-01&to=2026-03-31";

    let (s, r) = send(&app, "GET", base, Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(names(&r), ["Water", "Juice", "Soda"], "by revenue");
    assert_eq!(
        (
            r["items"][0]["units"].as_i64(),
            r["items"][0]["revenue_cents"].as_i64()
        ),
        (Some(30), Some(150_000))
    );

    let (_, by_units) = send(
        &app,
        "GET",
        &format!("{base}&sort=units"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(names(&by_units), ["Water", "Soda", "Juice"]);

    let (_, one) = send(&app, "GET", &format!("{base}&limit=1"), Some(&admin), None).await;
    assert_eq!(one["items"].as_array().unwrap().len(), 1);

    let (_, variants) = send(
        &app,
        "GET",
        &format!("{base}&by=variant"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(variants["items"][0]["sku"], "W1");
}

#[sqlx::test]
async fn orders_by_status_lists_every_status(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    for status in ["pending_payment", "pending_payment", "paid", "cancelled"] {
        plain_order(&pool, status).await;
    }
    let (s, r) = send(
        &app,
        "GET",
        "/admin/analytics/orders-by-status",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["total"], 4);

    let statuses = r["statuses"].as_array().unwrap();
    assert_eq!(statuses.len(), 6, "zero counts are included");
    let count = |name: &str| {
        statuses.iter().find(|s| s["status"] == name).unwrap()["count"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(
        [
            count("pending_payment"),
            count("paid"),
            count("processing"),
            count("out_for_delivery"),
            count("delivered"),
            count("cancelled")
        ],
        [2, 1, 0, 0, 0, 1]
    );
}

#[sqlx::test]
async fn low_stock_uses_available_stock_after_reservations(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    product(&pool, &app, &admin, "Soda", 6000, 3, "S1").await; // low
    product(&pool, &app, &admin, "Water", 5000, 0, "W1").await; // out of stock
    product(&pool, &app, &admin, "Juice", 15000, 50, "J1").await; // plenty
    let cola = product(&pool, &app, &admin, "Cola", 6000, 8, "C1").await; // 8 on hand, 4 held -> 4 available
    let retired = make_product(&app, &admin, "Retired", 6000, 1, "R1").await; // inactive: never listed

    let order = plain_order(&pool, "pending_payment").await;
    sqlx::query(
        "INSERT INTO stock_reservations (order_id, variant_id, quantity, expires_at)
                 VALUES ($1, $2, 4, now() + interval '15 minutes')",
    )
    .bind(order)
    .bind(cola)
    .execute(&pool)
    .await
    .unwrap();
    send(
        &app,
        "DELETE",
        &format!("/admin/products/{}", retired["id"].as_str().unwrap()),
        Some(&admin),
        None,
    )
    .await;

    let (s, r) = send(
        &app,
        "GET",
        "/admin/analytics/low-stock",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(
        (r["threshold"].as_i64(), r["total"].as_i64()),
        (Some(5), Some(3))
    );
    let skus: Vec<&str> = r["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["sku"].as_str().unwrap())
        .collect();
    assert_eq!(skus, ["W1", "S1", "C1"], "emptiest first");
    assert_eq!(
        (
            r["items"][2]["stock_on_hand"].as_i64(),
            r["items"][2]["reserved"].as_i64(),
            r["items"][2]["available"].as_i64()
        ),
        (Some(8), Some(4), Some(4))
    );

    // the shop-wide setting drives the default, and is validated
    let (s, body) = send(
        &app,
        "PATCH",
        "/admin/settings",
        Some(&admin),
        Some(json!({ "low_stock_threshold": -1 })),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body) = send(
        &app,
        "PATCH",
        "/admin/settings",
        Some(&admin),
        Some(json!({ "low_stock_threshold": 0 })),
    )
    .await;
    println!("PATCH status: {s}");
    println!("PATCH response: {body}");
    assert_eq!(s, StatusCode::OK, "{body}");
    let (_, r) = send(
        &app,
        "GET",
        "/admin/analytics/low-stock",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(
        (r["threshold"].as_i64(), r["total"].as_i64()),
        (Some(0), Some(1)),
        "only the empty one"
    );

    // the threshold is internal: customers don't see it, admins do
    let (_, public) = send(&app, "GET", "/settings", None, None).await;
    assert!(public.get("low_stock_threshold").is_none());
    let (_, full) = send(&app, "GET", "/admin/settings", Some(&admin), None).await;
    assert_eq!(full["low_stock_threshold"], 0);
}

#[sqlx::test]
async fn overview_summarises_today_and_flags_problem_payments(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let soda = product(&pool, &app, &admin, "Soda", 6000, 2, "S1").await; // 2 on hand: low at the default threshold

    paid_order(&pool, Utc::now(), 0, &[(soda, 1)]).await;
    let waiting = plain_order(&pool, "pending_payment").await;
    sqlx::query(
        "INSERT INTO payments (order_id, status, phone, amount_cents, shortcode, needs_review, review_reason)
         VALUES ($1, 'succeeded', '254712345678', 12000, '174379', TRUE, 'order_not_payable')",
    )
    .bind(waiting).execute(&pool).await.unwrap();

    let (s, o) = send(&app, "GET", "/admin/analytics/overview", Some(&admin), None).await;
    assert_eq!(s, StatusCode::OK, "{o}");
    assert_eq!(
        (
            o["today"]["orders"].as_i64(),
            o["today"]["revenue_cents"].as_i64()
        ),
        (Some(1), Some(6_000))
    );
    assert_eq!(o["this_month"]["revenue_cents"], 6_000);
    assert_eq!(o["pending_payment_orders"], 1);
    assert_eq!(o["low_stock_count"], 1);
    assert_eq!(o["payments_needing_review"]["count"], 1);
    assert_eq!(o["payments_needing_review"]["amount_cents"], 12_000);
    assert!(o["payments_needing_review"]["oldest_at"].is_string());
}
