mod common;
use axum::{Router, http::StatusCode};
use backend::models::users::UserRole;
use common::{make_product, send, send_with, user_token};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn variant_id(product: &Value) -> String {
    product["variants"][0]["id"].as_str().unwrap().to_string()
}

async fn add(
    app: &Router,
    auth: Option<&str>,
    cart: Option<&str>,
    variant: &str,
    qty: i32,
) -> (StatusCode, Value) {
    send_with(
        app,
        "POST",
        "/cart/items",
        auth,
        cart,
        Some(json!({ "variant_id": variant, "quantity": qty })),
    )
    .await
}

fn items_len(body: &Value) -> usize {
    body["items"].as_array().unwrap().len()
}

#[sqlx::test]
async fn adding_sums_quantities_and_enforces_the_line_cap(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 100, "S1").await;
    let vid = variant_id(&p);

    let (s, body) = add(&app, None, None, &vid, 12).await;
    assert_eq!(s, StatusCode::OK);
    let token = body["cart_token"]
        .as_str()
        .expect("guests get a token")
        .to_string();

    let (s, body) = add(&app, None, Some(&token), &vid, 8).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        (
            body["items"][0]["quantity"].as_i64(),
            body["subtotal_cents"].as_i64()
        ),
        (Some(20), Some(120_000))
    );

    for qty in [1, 0, -1, 21] {
        let (s, _) = add(&app, None, Some(&token), &vid, qty).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "qty {qty}");
    }
}

#[sqlx::test]
async fn cart_is_limited_to_50_lines(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let mut token: Option<String> = None;

    for i in 0..51 {
        let p = make_product(
            &app,
            &admin,
            &format!("Item {i}"),
            1000,
            5,
            &format!("SKU-{i}"),
        )
        .await;
        let (s, body) = add(&app, None, token.as_deref(), &variant_id(&p), 1).await;
        if i < 50 {
            assert_eq!(s, StatusCode::OK, "line {i}");
            if token.is_none() {
                token = Some(body["cart_token"].as_str().unwrap().to_string());
            }
        } else {
            assert_eq!(
                s,
                StatusCode::UNPROCESSABLE_ENTITY,
                "the 51st line must be rejected"
            );
        }
    }
}

#[sqlx::test]
async fn deactivated_items_are_flagged_and_cannot_be_added(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 10, "S1").await;
    let vid = variant_id(&p);

    let (_, body) = add(&app, None, None, &vid, 2).await;
    let token = body["cart_token"].as_str().unwrap().to_string();

    let uri = format!("/admin/products/{}", p["id"].as_str().unwrap());
    let (s, _) = send(&app, "DELETE", &uri, Some(&admin), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);

    let (_, cart) = send_with(&app, "GET", "/cart", None, Some(&token), None).await;
    assert_eq!(cart["items"][0]["purchasable"], false);
    assert_eq!(
        (cart["has_issues"].clone(), cart["subtotal_cents"].clone()),
        (json!(true), json!(0))
    );

    let (s, _) = add(&app, None, Some(&token), &vid, 1).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn carts_show_current_prices(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, 10, "S1").await;
    let vid = variant_id(&p);

    let (_, body) = add(&app, None, None, &vid, 2).await;
    let token = body["cart_token"].as_str().unwrap().to_string();
    assert_eq!(body["subtotal_cents"], 12_000);

    let (s, _) = send(
        &app,
        "PATCH",
        &format!("/admin/variants/{vid}"),
        Some(&admin),
        Some(json!({ "price_cents": 7000 })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);

    let (_, cart) = send_with(&app, "GET", "/cart", None, Some(&token), None).await;
    assert_eq!(
        (
            cart["items"][0]["unit_price_cents"].as_i64(),
            cart["subtotal_cents"].as_i64()
        ),
        (Some(7000), Some(14_000))
    );
}

#[sqlx::test]
async fn carts_are_private(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let user = user_token(&pool, UserRole::Customer).await;
    let vid = variant_id(&make_product(&app, &admin, "Soda", 6000, 10, "S1").await);

    let (_, guest) = add(&app, None, None, &vid, 1).await;
    assert_eq!(guest["item_count"], 1);

    // A made-up token sees nothing, and reading never creates a cart.
    let (s, other) = send_with(
        &app,
        "GET",
        "/cart",
        None,
        Some(&Uuid::new_v4().to_string()),
        None,
    )
    .await;
    assert_eq!((s, items_len(&other)), (StatusCode::OK, 0));

    // A malformed token is a clear error, not an empty cart.
    let (s, _) = send_with(&app, "GET", "/cart", None, Some("not-a-uuid"), None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // A user's cart token must not work as a guest token.
    let (_, mine) = add(&app, Some(&user), None, &vid, 1).await;
    assert!(
        mine["cart_token"].is_null(),
        "user carts never expose a token"
    );
    let user_cart_token: Uuid =
        sqlx::query_scalar("SELECT token FROM carts WHERE user_id IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    let (_, stolen) = send_with(
        &app,
        "GET",
        "/cart",
        None,
        Some(&user_cart_token.to_string()),
        None,
    )
    .await;
    assert_eq!(items_len(&stolen), 0);
}

#[sqlx::test]
async fn merge_combines_carts_and_removes_the_guest_cart(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let user = user_token(&pool, UserRole::Customer).await;
    let soda = variant_id(&make_product(&app, &admin, "Soda", 6000, 100, "S1").await);
    let water = variant_id(&make_product(&app, &admin, "Water", 5000, 100, "W1").await);

    add(&app, Some(&user), None, &soda, 3).await;
    let (_, g) = add(&app, None, None, &soda, 2).await;
    let guest = g["cart_token"].as_str().unwrap().to_string();
    add(&app, None, Some(&guest), &water, 1).await;

    let (s, _) = send_with(&app, "POST", "/cart/merge", None, Some(&guest), None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "merging requires a login");

    let (s, merged) = send_with(&app, "POST", "/cart/merge", Some(&user), Some(&guest), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(merged["items"][0]["quantity"], 5, "Soda: 3 + 2"); // Soda sorts before Water
    assert_eq!(merged["items"][1]["quantity"], 1);

    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM carts WHERE token = $1")
        .bind(guest.parse::<Uuid>().unwrap())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0, "the guest cart is deleted");

    // React may call merge twice; the second call must be harmless.
    let (s, again) = send_with(&app, "POST", "/cart/merge", Some(&user), Some(&guest), None).await;
    assert_eq!((s, again["item_count"].as_i64()), (StatusCode::OK, Some(6)));
}
