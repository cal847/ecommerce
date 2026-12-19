mod common;
use axum::{Router, http::StatusCode};
use backend::models::users::UserRole;
use common::{make_product, send, send_full, user_token};
use serde_json::{Value, json};
use sqlx::PgPool;

async fn guest_cart(app: &Router, product: &Value, qty: i32) -> String {
    let vid = product["variants"][0]["id"].as_str().unwrap();
    let (_, b) = send(
        app,
        "POST",
        "/cart/items",
        None,
        Some(json!({ "variant_id": vid, "quantity": qty })),
    )
    .await;
    b["cart_token"].as_str().unwrap().to_string()
}

async fn place(app: &Router, cart: &str, key: &str) -> (StatusCode, Value) {
    send_full(
        app,
        "POST",
        "/checkout",
        None,
        &[("x-cart-token", cart), ("idempotency-key", key)],
        Some(
            json!({ "customer_name": "Jane", "customer_phone": "0712345678",
                     "delivery_address": "Moi Avenue, Nairobi" }),
        ),
    )
    .await
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

#[sqlx::test]
async fn two_buyers_one_unit_exactly_one_wins(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 1, "S1").await;
    let (a, b) = (guest_cart(&app, &p, 1).await, guest_cart(&app, &p, 1).await);

    let (ra, rb) = tokio::join!(
        place(&app, &a, "key-aaaaaaaa"),
        place(&app, &b, "key-bbbbbbbb")
    );
    let mut statuses = [ra.0, rb.0];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::CREATED, StatusCode::CONFLICT]);
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM stock_reservations WHERE status = 'active'"
        )
        .await,
        1
    );
}

#[sqlx::test]
async fn order_uses_current_prices_and_freezes_them(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 10, "S1").await;
    let vid = p["variants"][0]["id"].as_str().unwrap();
    let cart = guest_cart(&app, &p, 2).await;

    send(
        &app,
        "PATCH",
        &format!("/admin/variants/{vid}"),
        Some(&admin),
        Some(json!({ "price_cents": 7000 })),
    )
    .await;
    let (s, order) = place(&app, &cart, "key-11111111").await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(
        (
            order["subtotal_cents"].as_i64(),
            order["total_cents"].as_i64()
        ),
        (Some(14_000), Some(14_000))
    );
    assert_eq!(order["delivery_fee_cents"], 0);

    send(
        &app,
        "PATCH",
        &format!("/admin/variants/{vid}"),
        Some(&admin),
        Some(json!({ "price_cents": 9000 })),
    )
    .await;
    let (_, again) = send(
        &app,
        "POST",
        "/orders/lookup",
        None,
        Some(json!({ "public_token": order["public_token"], "phone": "+254712345678" })),
    )
    .await;
    assert_eq!(
        again["items"][0]["unit_price_cents"], 7000,
        "later price changes never rewrite history"
    );
}

#[sqlx::test]
async fn same_idempotency_key_creates_one_order(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 10, "S1").await;
    let cart = guest_cart(&app, &p, 2).await;

    let (s1, o1) = place(&app, &cart, "key-retry-01").await;
    let (s2, o2) = place(&app, &cart, "key-retry-01").await;
    assert_eq!((s1, s2), (StatusCode::CREATED, StatusCode::OK));
    assert_eq!(o1["id"], o2["id"]);
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM orders").await, 1);
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM stock_reservations").await,
        1
    );

    let (s, _) = send_full(&app, "POST", "/checkout", None, &[("x-cart-token", &cart)],
        Some(json!({ "customer_name": "J", "customer_phone": "0712345678", "delivery_address": "x" }))).await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "the key header is mandatory"
    );
}

#[sqlx::test]
async fn minimum_order_is_enforced_server_side(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let customer = user_token(&pool, UserRole::Customer).await;
    let p = make_product(&app, &admin, "Soda", 6000, 10, "S1").await;
    let cart = guest_cart(&app, &p, 2).await; // KES 120

    let (s, _) = send(
        &app,
        "PATCH",
        "/admin/settings",
        Some(&customer),
        Some(json!({ "min_order_cents": 50_000 })),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = send(
        &app,
        "PATCH",
        "/admin/settings",
        Some(&admin),
        Some(json!({ "min_order_cents": 50_050 })),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "whole shillings only");
    let (s, _) = send(
        &app,
        "PATCH",
        "/admin/settings",
        Some(&admin),
        Some(json!({ "min_order_cents": 50_000 })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let (s, body) = place(&app, &cart, "key-22222222").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("minimum order is KES 500")
    );
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM orders").await, 0);

    let (_, view) = send(&app, "GET", "/cart", None, None).await; // a rejected checkout leaves the cart alone
    let _ = view;
    let (_, still) =
        send_full(&app, "GET", "/cart", None, &[("x-cart-token", &cart)], None).await;    assert_eq!(still["item_count"], 2);
}

#[sqlx::test]
async fn expired_orders_are_cancelled_and_stock_returns(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 5, "S1").await;
    let slug = p["slug"].as_str().unwrap();
    let cart = guest_cart(&app, &p, 5).await;
    place(&app, &cart, "key-33333333").await;

    let (_, held) = send(&app, "GET", &format!("/products/{slug}"), None, None).await;
    assert_eq!(held["variants"][0]["available"], 0);

    // Not yet expired: the job leaves it alone.
    assert_eq!(
        backend::services::orders::expire_stale(&pool)
            .await
            .unwrap(),
        0
    );

    sqlx::query("UPDATE stock_reservations SET expires_at = now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        backend::services::orders::expire_stale(&pool)
            .await
            .unwrap(),
        1
    );

    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM orders WHERE status = 'cancelled'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM stock_reservations WHERE status = 'released'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM order_status_history WHERE to_status = 'cancelled'"
        )
        .await,
        1
    );
    let (_, free) = send(&app, "GET", &format!("/products/{slug}"), None, None).await;
    assert_eq!(free["variants"][0]["available"], 5);
}

#[sqlx::test]
async fn guest_lookup_and_cancel_need_the_right_phone(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 10, "S1").await;
    let cart = guest_cart(&app, &p, 1).await;
    let (_, order) = place(&app, &cart, "key-44444444").await;
    let token = order["public_token"].as_str().unwrap();

    let lookup = |phone: &str| json!({ "public_token": token, "phone": phone });
    let (s, _) = send(
        &app,
        "POST",
        "/orders/lookup",
        None,
        Some(lookup("0799999999")),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = send(
        &app,
        "POST",
        "/orders/lookup",
        None,
        Some(lookup("0712345678")),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let cancel_uri = format!("/orders/{token}/cancel");
    let (s, _) = send(
        &app,
        "POST",
        &cancel_uri,
        None,
        Some(json!({ "phone": "0799999999" })),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, done) = send(
        &app,
        "POST",
        &cancel_uri,
        None,
        Some(json!({ "phone": "0712345678" })),
    )
    .await;
    assert_eq!(
        (s, done["status"].as_str()),
        (StatusCode::OK, Some("cancelled"))
    );
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM stock_reservations WHERE status = 'active'"
        )
        .await,
        0
    );

    let (s, _) = send(
        &app,
        "POST",
        &cancel_uri,
        None,
        Some(json!({ "phone": "0712345678" })),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "cancelling twice is rejected");
}

#[sqlx::test]
async fn paid_orders_cannot_be_cancelled(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 10, "S1").await;
    let cart = guest_cart(&app, &p, 1).await;
    let (_, order) = place(&app, &cart, "key-55555555").await;

    sqlx::query("UPDATE orders SET status = 'paid'")
        .execute(&pool)
        .await
        .unwrap();
    let uri = format!("/orders/{}/cancel", order["public_token"].as_str().unwrap());
    let (s, _) = send(
        &app,
        "POST",
        &uri,
        None,
        Some(json!({ "phone": "0712345678" })),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
}
