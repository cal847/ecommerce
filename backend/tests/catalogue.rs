mod common;
use axum::http::StatusCode;
use backend::models::users::UserRole;
use common::{make_product, send, user_token, uuid_at};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test]
async fn admin_routes_reject_anonymous_and_customers(pool: PgPool) {
    let app = common::app(pool.clone());
    let customer = user_token(&pool, UserRole::Customer).await;
    let id = Uuid::new_v4();
    let routes = [
        ("GET", "/admin/products".to_string()),
        ("POST", "/admin/products".to_string()),
        ("PATCH", format!("/admin/products/{id}")),
        ("DELETE", format!("/admin/products/{id}")),
        ("POST", format!("/admin/products/{id}/variants")),
        ("POST", format!("/admin/products/{id}/images")),
        ("PATCH", format!("/admin/variants/{id}")),
        ("POST", format!("/admin/variants/{id}/stock")),
        ("DELETE", format!("/admin/images/{id}")),
        ("POST", "/admin/categories".to_string()),
        ("PATCH", format!("/admin/categories/{id}")),
    ];
    for (method, uri) in &routes {
        let (s, _) = send(&app, method, uri, None, None).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{method} {uri} anonymous");
        let (s, _) = send(&app, method, uri, Some(&customer), None).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{method} {uri} customer");
    }
}

#[sqlx::test]
async fn duplicate_sku_leaves_no_partial_product(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;

    let (status, body) = send(
        &app,
        "POST",
        "/admin/products",
        Some(&admin),
        Some(json!({
            "name": "Soda",
            "variants": [
                { "sku": "SODA-1", "name": "500ml", "price_cents": 6000, "stock_on_hand": 5 },
                { "sku": "SODA-1", "name": "1l",    "price_cents": 10000, "stock_on_hand": 5 },
            ],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "conflict");

    let products: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM products")
        .fetch_one(&pool)
        .await
        .unwrap();
    let audits: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        (products, audits),
        (0, 0),
        "a failed create must roll back everything"
    );
}

#[sqlx::test]
async fn inactive_products_are_hidden_from_shoppers_only(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 10, "SODA-500").await;
    let slug = p["slug"].as_str().unwrap();
    let id = p["id"].as_str().unwrap();

    let (s, body) = send(&app, "GET", &format!("/products/{slug}"), None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        body["variants"][0].get("stock_on_hand").is_none(),
        "shoppers must not see raw stock"
    );
    assert_eq!(body["variants"][0]["available"], 10);

    let (s, _) = send(
        &app,
        "DELETE",
        &format!("/admin/products/{id}"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);

    let (s, _) = send(&app, "GET", &format!("/products/{slug}"), None, None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (_, public) = send(&app, "GET", "/products", None, None).await;
    let (_, admin_view) = send(&app, "GET", "/admin/products", Some(&admin), None).await;
    assert_eq!(
        (public["total"].clone(), admin_view["total"].clone()),
        (json!(0), json!(1))
    );

    let (s, _) = send(
        &app,
        "PATCH",
        &format!("/admin/products/{id}"),
        Some(&admin),
        Some(json!({ "is_active": true })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = send(&app, "GET", &format!("/products/{slug}"), None, None).await;
    assert_eq!(s, StatusCode::OK);
}

#[sqlx::test]
async fn search_filter_sort_and_pagination(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    make_product(&app, &admin, "Soda", 6000, 10, "S1").await;
    make_product(&app, &admin, "Water", 5000, 0, "W1").await;
    make_product(&app, &admin, "Juice", 15000, 5, "J1").await;

    let total = |b: &serde_json::Value| b["total"].as_i64().unwrap();
    let (_, all) = send(&app, "GET", "/products", None, None).await;
    assert_eq!(total(&all), 3);

    let (_, q) = send(&app, "GET", "/products?q=sod", None, None).await;
    assert_eq!(
        (total(&q), q["items"][0]["name"].as_str()),
        (1, Some("Soda"))
    );

    let (_, stocked) = send(&app, "GET", "/products?in_stock=true", None, None).await;
    assert_eq!(total(&stocked), 2, "Water has no stock");

    let (_, pricey) = send(&app, "GET", "/products?min_price_cents=10000", None, None).await;
    assert_eq!(
        (total(&pricey), pricey["items"][0]["name"].as_str()),
        (1, Some("Juice"))
    );

    let (_, sorted) = send(
        &app,
        "GET",
        "/products?sort=price_desc&per_page=2",
        None,
        None,
    )
    .await;
    assert_eq!(sorted["items"].as_array().unwrap().len(), 2);
    assert_eq!(
        (sorted["items"][0]["name"].as_str(), total(&sorted)),
        (Some("Juice"), 3)
    );

    let (_, page2) = send(
        &app,
        "GET",
        "/products?sort=price_desc&per_page=2&page=2",
        None,
        None,
    )
    .await;
    assert_eq!(page2["items"].as_array().unwrap().len(), 1);

    let (_, clamped) = send(&app, "GET", "/products?per_page=9999", None, None).await;
    assert_eq!(clamped["per_page"], 50);
}

async fn on_hand(pool: &PgPool, id: Uuid) -> i32 {
    sqlx::query_scalar("SELECT stock_on_hand FROM product_variants WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test]
async fn stock_adjustment_rules(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 10, "S1").await;
    let vid = uuid_at(&p["variants"][0]["id"]);
    let uri = format!("/admin/variants/{vid}/stock");
    let adjust =
        |delta: i32, reason: &str| json!({ "delta": delta, "reason": reason, "note": "test" });

    // Below zero is rejected.
    let (s, _) = send(
        &app,
        "POST",
        &uri,
        Some(&admin),
        Some(adjust(-11, "damage")),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // Reason must match direction; a note is mandatory.
    let (s, _) = send(
        &app,
        "POST",
        &uri,
        Some(&admin),
        Some(adjust(-1, "restock")),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _) = send(
        &app,
        "POST",
        &uri,
        Some(&admin),
        Some(json!({ "delta": 1, "reason": "restock" })),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // Units held by a pending order cannot be removed.
    let order_id: Uuid = sqlx::query_scalar(
        "INSERT INTO orders (customer_name, customer_phone, delivery_address,
                             subtotal_cents, delivery_fee_cents, total_cents)
         VALUES ('t', '254700000000', 'x', 100, 0, 100) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO stock_reservations (order_id, variant_id, quantity, expires_at)
         VALUES ($1, $2, 4, now() + interval '15 minutes')",
    )
    .bind(order_id)
    .bind(vid)
    .execute(&pool)
    .await
    .unwrap();

    let (s, _) = send(&app, "POST", &uri, Some(&admin), Some(adjust(-7, "damage"))).await; // 10-7=3 < 4 held
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(
        on_hand(&pool, vid).await,
        10,
        "a rejected adjustment changes nothing"
    );

    let (s, _) = send(&app, "POST", &uri, Some(&admin), Some(adjust(-6, "damage"))).await; // exactly the free units
    assert_eq!(s, StatusCode::OK);
    assert_eq!(on_hand(&pool, vid).await, 4);

    let audits: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM audit_log WHERE action = 'stock.adjusted'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(audits, 1, "only the successful adjustment is audited");
}

#[sqlx::test]
async fn concurrent_adjustments_do_not_lose_updates(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 0, "S1").await;
    let vid = uuid_at(&p["variants"][0]["id"]);
    let uri = format!("/admin/variants/{vid}/stock");
    let body = || Some(json!({ "delta": 5, "reason": "restock", "note": "delivery" }));

    let (a, b) = tokio::join!(
        send(&app, "POST", &uri, Some(&admin), body()),
        send(&app, "POST", &uri, Some(&admin), body()),
    );
    assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK));
    assert_eq!(
        on_hand(&pool, vid).await,
        10,
        "FOR UPDATE must serialise the two writers"
    );
}

#[sqlx::test]
async fn price_change_is_audited_and_validated(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 10, "S1").await;
    let uri = format!(
        "/admin/variants/{}",
        p["variants"][0]["id"].as_str().unwrap()
    );

    let (s, _) = send(
        &app,
        "PATCH",
        &uri,
        Some(&admin),
        Some(json!({ "price_cents": 6050 })),
    )
    .await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "prices must be whole shillings"
    );

    let (s, v) = send(
        &app,
        "PATCH",
        &uri,
        Some(&admin),
        Some(json!({ "price_cents": 7000 })),
    )
    .await;
    assert_eq!((s, v["price_cents"].as_i64()), (StatusCode::OK, Some(7000)));

    let meta: serde_json::Value =
        sqlx::query_scalar("SELECT metadata FROM audit_log WHERE action = 'variant.price_changed'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        (
            meta["before"]["price_cents"].as_i64(),
            meta["after"]["price_cents"].as_i64()
        ),
        (Some(6000), Some(7000))
    );
}

#[sqlx::test]
async fn category_cannot_be_moved_under_its_own_child(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let (_, parent) = send(
        &app,
        "POST",
        "/admin/categories",
        Some(&admin),
        Some(json!({ "name": "Drinks" })),
    )
    .await;
    let (_, child) = send(
        &app,
        "POST",
        "/admin/categories",
        Some(&admin),
        Some(json!({ "name": "Soda", "parent_id": parent["id"] })),
    )
    .await;

    let (s, _) = send(
        &app,
        "PATCH",
        &format!("/admin/categories/{}", parent["id"].as_str().unwrap()),
        Some(&admin),
        Some(json!({ "parent_id": child["id"] })),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
}
