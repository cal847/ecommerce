mod common;
use axum::{Router, http::StatusCode};
use backend::models::users::UserRole;
use common::{send, user_token, user_with_token};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// Inserts an order in the given status plus its delivery, bypassing checkout and payment.
/// Returns (order id, delivery id, public token). The customer phone is 0712345678.
async fn order_with_delivery(pool: &PgPool, status: &str) -> (Uuid, Uuid, Uuid) {
    let (order, token): (Uuid, Uuid) = sqlx::query_as(
        "INSERT INTO orders (status, customer_name, customer_phone, delivery_address,
                             subtotal_cents, delivery_fee_cents, total_cents)
         VALUES ($1::text::order_status, 'Jane', '254712345678', 'Moi Avenue', 6000, 0, 6000)
         RETURNING id, public_token",
    )
    .bind(status)
    .fetch_one(pool)
    .await
    .unwrap();
    let delivery: Uuid =
        sqlx::query_scalar("INSERT INTO deliveries (order_id) VALUES ($1) RETURNING id")
            .bind(order)
            .fetch_one(pool)
            .await
            .unwrap();
    (order, delivery, token)
}

async fn assign(app: &Router, admin: &str, delivery: Uuid, rider: Uuid) -> (StatusCode, Value) {
    send(
        app,
        "POST",
        &format!("/admin/deliveries/{delivery}/assign"),
        Some(admin),
        Some(json!({ "rider_id": rider })),
    )
    .await
}

async fn report(
    app: &Router,
    rider: &str,
    delivery: Uuid,
    status: &str,
    note: Option<&str>,
) -> (StatusCode, Value) {
    send(
        app,
        "PATCH",
        &format!("/rider/deliveries/{delivery}/status"),
        Some(rider),
        Some(json!({ "status": status, "note": note })),
    )
    .await
}

async fn order_status(pool: &PgPool, id: Uuid) -> String {
    sqlx::query_scalar("SELECT status::text FROM orders WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test]
async fn roles_are_kept_apart(pool: PgPool) {
    let app = common::app(pool.clone());
    let customer = user_token(&pool, UserRole::Customer).await;
    let rider = user_token(&pool, UserRole::Rider).await;
    let admin = user_token(&pool, UserRole::Admin).await;
    let id = Uuid::new_v4();

    let rider_routes = [
        ("GET", "/rider/deliveries".to_string()),
        ("PATCH", format!("/rider/deliveries/{id}/status")),
    ];
    for (m, u) in &rider_routes {
        assert_eq!(
            send(&app, m, u, None, None).await.0,
            StatusCode::UNAUTHORIZED,
            "{m} {u} anonymous"
        );
        assert_eq!(
            send(&app, m, u, Some(&customer), None).await.0,
            StatusCode::FORBIDDEN,
            "{m} {u} customer"
        );
        assert_eq!(
            send(&app, m, u, Some(&admin), None).await.0,
            StatusCode::FORBIDDEN,
            "{m} {u} admin"
        );
    }
    let admin_routes = [
        ("GET", "/admin/deliveries".to_string()),
        ("GET", "/admin/riders".to_string()),
        ("POST", format!("/admin/deliveries/{id}/assign")),
    ];
    for (m, u) in &admin_routes {
        assert_eq!(
            send(&app, m, u, None, None).await.0,
            StatusCode::UNAUTHORIZED,
            "{m} {u} anonymous"
        );
        assert_eq!(
            send(&app, m, u, Some(&customer), None).await.0,
            StatusCode::FORBIDDEN,
            "{m} {u} customer"
        );
        assert_eq!(
            send(&app, m, u, Some(&rider), None).await.0,
            StatusCode::FORBIDDEN,
            "{m} {u} rider"
        );
    }
}

#[sqlx::test]
async fn paid_order_goes_all_the_way_to_delivered(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let (rider_id, rider) = user_with_token(&pool, UserRole::Rider).await;
    let (order, delivery, _) = order_with_delivery(&pool, "paid").await;

    let (_, queue) = send(
        &app,
        "GET",
        "/admin/deliveries?status=unassigned",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(queue["total"], 1);

    let (s, _) = assign(&app, &admin, delivery, rider_id).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        order_status(&pool, order).await,
        "processing",
        "assigning a paid order starts processing"
    );

    assert_eq!(
        report(&app, &rider, delivery, "picked_up", None).await.0,
        StatusCode::OK
    );
    assert_eq!(order_status(&pool, order).await, "out_for_delivery");
    let (s, done) = report(&app, &rider, delivery, "delivered", None).await;
    assert_eq!(
        (s, done["order_status"].as_str()),
        (StatusCode::OK, Some("delivered"))
    );

    let history: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM order_status_history WHERE order_id = $1")
            .bind(order)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        history, 3,
        "paid->processing, ->out_for_delivery, ->delivered"
    );
    let stamped: bool =
        sqlx::query_scalar("SELECT delivered_at IS NOT NULL FROM deliveries WHERE id = $1")
            .bind(delivery)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(stamped);

    // finished deliveries leave the rider's default list and the admin queue
    let (_, mine) = send(&app, "GET", "/rider/deliveries", Some(&rider), None).await;
    assert_eq!(mine["total"], 0);
    let (_, open) = send(&app, "GET", "/admin/deliveries", Some(&admin), None).await;
    assert_eq!(open["total"], 0);
}

#[sqlx::test]
async fn riders_only_see_and_touch_their_own_deliveries(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let (a_id, a) = user_with_token(&pool, UserRole::Rider).await;
    let (_, b) = user_with_token(&pool, UserRole::Rider).await;
    let (_, delivery, _) = order_with_delivery(&pool, "paid").await;
    assign(&app, &admin, delivery, a_id).await;

    let (s, _) = report(&app, &b, delivery, "picked_up", None).await;
    assert_eq!(
        s,
        StatusCode::NOT_FOUND,
        "another rider's delivery looks like it doesn't exist"
    );
    let (_, theirs) = send(&app, "GET", "/rider/deliveries", Some(&b), None).await;
    assert_eq!(theirs["total"], 0);

    let (_, mine) = send(&app, "GET", "/rider/deliveries", Some(&a), None).await;
    assert_eq!(mine["total"], 1);
    assert_eq!(
        mine["items"][0]["customer_phone"], "254712345678",
        "assigned riders get what they need to deliver"
    );
    assert!(
        mine["items"][0].get("total_cents").is_none(),
        "riders never see payment details"
    );
}

#[sqlx::test]
async fn skipping_a_step_is_refused_and_changes_nothing(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let (rider_id, rider) = user_with_token(&pool, UserRole::Rider).await;
    let (order, delivery, _) = order_with_delivery(&pool, "paid").await;
    assign(&app, &admin, delivery, rider_id).await;

    assert_eq!(
        report(&app, &rider, delivery, "delivered", None).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        report(&app, &rider, delivery, "assigned", None).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(order_status(&pool, order).await, "processing");
    let status: String = sqlx::query_scalar("SELECT status::text FROM deliveries WHERE id = $1")
        .bind(delivery)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "assigned");
}

#[sqlx::test]
async fn failed_delivery_returns_to_the_shop_and_can_be_reassigned(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let (a_id, a) = user_with_token(&pool, UserRole::Rider).await;
    let (b_id, b) = user_with_token(&pool, UserRole::Rider).await;
    let (order, delivery, _) = order_with_delivery(&pool, "paid").await;

    assign(&app, &admin, delivery, a_id).await;
    report(&app, &a, delivery, "picked_up", None).await;

    assert_eq!(
        report(&app, &a, delivery, "failed", None).await.0,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a note is mandatory"
    );
    let (s, _) = report(&app, &a, delivery, "failed", Some("customer not answering")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(order_status(&pool, order).await, "processing");

    let (s, d) = assign(&app, &admin, delivery, b_id).await;
    assert_eq!(
        (s, d["status"].as_str()),
        (StatusCode::OK, Some("assigned"))
    );
    assert_eq!(
        report(&app, &a, delivery, "picked_up", None).await.0,
        StatusCode::NOT_FOUND,
        "the old rider lost access"
    );
    assert_eq!(
        report(&app, &b, delivery, "picked_up", None).await.0,
        StatusCode::OK
    );
}

#[sqlx::test]
async fn assignment_rules(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let (rider_id, rider) = user_with_token(&pool, UserRole::Rider).await;
    let (customer_id, _) = user_with_token(&pool, UserRole::Customer).await;
    let (retired_id, _) = user_with_token(&pool, UserRole::Rider).await;
    sqlx::query("UPDATE users SET is_active = FALSE WHERE id = $1")
        .bind(retired_id)
        .execute(&pool)
        .await
        .unwrap();

    let (_, delivery, _) = order_with_delivery(&pool, "paid").await;
    assert_eq!(
        assign(&app, &admin, delivery, customer_id).await.0,
        StatusCode::UNPROCESSABLE_ENTITY,
        "not a rider"
    );
    assert_eq!(
        assign(&app, &admin, delivery, retired_id).await.0,
        StatusCode::UNPROCESSABLE_ENTITY,
        "inactive rider"
    );
    assert_eq!(
        assign(&app, &admin, Uuid::new_v4(), rider_id).await.0,
        StatusCode::NOT_FOUND
    );

    let (_, unpaid, _) = order_with_delivery(&pool, "pending_payment").await;
    assert_eq!(
        assign(&app, &admin, unpaid, rider_id).await.0,
        StatusCode::CONFLICT,
        "unpaid orders can't be dispatched"
    );

    assert_eq!(
        assign(&app, &admin, delivery, rider_id).await.0,
        StatusCode::OK
    );
    report(&app, &rider, delivery, "picked_up", None).await;
    assert_eq!(
        assign(&app, &admin, delivery, rider_id).await.0,
        StatusCode::CONFLICT,
        "can't reassign a parcel already out"
    );

    let audits: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM audit_log WHERE action = 'delivery.assigned'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(audits, 1, "only the successful assignment is audited");

    let (_, riders) = send(&app, "GET", "/admin/riders", Some(&admin), None).await;
    assert_eq!(
        riders.as_array().unwrap().len(),
        1,
        "the inactive rider is not listed"
    );
    assert_eq!(riders[0]["active_deliveries"], 1);
}

#[sqlx::test]
async fn two_simultaneous_pickups_produce_one_success(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let (rider_id, rider) = user_with_token(&pool, UserRole::Rider).await;
    let (order, delivery, _) = order_with_delivery(&pool, "paid").await;
    assign(&app, &admin, delivery, rider_id).await;

    let (x, y) = tokio::join!(
        report(&app, &rider, delivery, "picked_up", None),
        report(&app, &rider, delivery, "picked_up", None),
    );
    let mut codes = [x.0, y.0];
    codes.sort();
    assert_eq!(codes, [StatusCode::OK, StatusCode::CONFLICT]);

    let history: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM order_status_history WHERE to_status = 'out_for_delivery'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(history, 1);
    assert_eq!(order_status(&pool, order).await, "out_for_delivery");
}

#[sqlx::test]
async fn customers_see_the_rider_only_when_it_helps(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let (rider_id, rider) = user_with_token(&pool, UserRole::Rider).await;
    sqlx::query(
        "UPDATE users SET full_name = 'Peter Otieno', phone = '254722000111' WHERE id = $1",
    )
    .bind(rider_id)
    .execute(&pool)
    .await
    .unwrap();
    let (_, delivery, token) = order_with_delivery(&pool, "paid").await;

    let lookup = || {
        send(
            &app,
            "POST",
            "/orders/lookup",
            None,
            Some(json!({ "public_token": token, "phone": "0712345678" })),
        )
    };

    let (_, o) = lookup().await;
    assert_eq!(o["delivery"]["status"], "unassigned");
    assert!(o["delivery"]["rider_first_name"].is_null());

    assign(&app, &admin, delivery, rider_id).await;
    let (_, o) = lookup().await;
    assert_eq!(o["delivery"]["rider_first_name"], "Peter");
    assert!(o["delivery"]["rider_phone"].is_null());

    report(&app, &rider, delivery, "picked_up", None).await;
    let (_, o) = lookup().await;
    assert_eq!(o["delivery"]["rider_phone"], "254722000111");

    report(&app, &rider, delivery, "delivered", None).await;
    let (_, o) = lookup().await;
    assert!(
        o["delivery"]["rider_phone"].is_null(),
        "the number is hidden again after delivery"
    );
}

#[sqlx::test]
async fn a_rider_with_active_parcels_cannot_be_demoted(pool: PgPool) {
    let app = common::app(pool.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let (rider_id, _) = user_with_token(&pool, UserRole::Rider).await;
    let (_, delivery, _) = order_with_delivery(&pool, "paid").await;
    assign(&app, &admin, delivery, rider_id).await;

    let (s, _) = send(
        &app,
        "PATCH",
        &format!("/admin/users/{rider_id}/role"),
        Some(&admin),
        Some(json!({ "role": "customer" })),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (s, _) = send(
        &app,
        "PATCH",
        &format!("/admin/users/{rider_id}/active"),
        Some(&admin),
        Some(json!({ "is_active": false })),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
}
