mod common;
use axum::{Router, http::StatusCode};
use backend::{
    models::users::UserRole,
    services::{mpesa_client::QueryResult, payments},
};
use common::{CALLBACK_SECRET, FakeMpesa, make_product, send, send_full, user_token};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::Arc;

struct Fx {
    app: Router,
    fake: Arc<FakeMpesa>,
    admin: String,
    token: String,
    pool: PgPool,
}

/// A guest order for `qty` sodas at KES 60 each (so KES 60 * qty), phone 0712345678, shop NOT yet configured.
async fn fixture(pool: PgPool, stock: i32, qty: i32) -> Fx {
    let fake = Arc::new(FakeMpesa::default());
    let app = common::app_with(pool.clone(), fake.clone());
    let admin = user_token(&pool, UserRole::Admin).await;
    let p = make_product(&app, &admin, "Soda", 6000, stock, "S1").await;
    let vid = p["variants"][0]["id"].as_str().unwrap();
    let (_, c) = send(
        &app,
        "POST",
        "/cart/items",
        None,
        Some(json!({ "variant_id": vid, "quantity": qty })),
    )
    .await;
    let cart = c["cart_token"].as_str().unwrap().to_string();
    let (s, order) = send_full(&app, "POST", "/checkout", None,
        &[("x-cart-token", cart.as_str()), ("idempotency-key", "key-pay-0001")],
        Some(json!({ "customer_name": "Jane", "customer_phone": "0712345678", "delivery_address": "Moi Avenue, Nairobi" }))).await;
    assert_eq!(s, StatusCode::CREATED, "{order}");
    Fx {
        app,
        fake,
        admin,
        token: order["public_token"].as_str().unwrap().to_string(),
        pool,
    }
}

impl Fx {
    async fn configure(&self) {
        let (s, b) = send(
            &self.app,
            "PATCH",
            "/admin/settings/mpesa",
            Some(&self.admin),
            Some(json!({ "kind": "paybill", "shortcode": "174379" })),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{b}");
    }
    async fn pay(&self, extra: Value) -> (StatusCode, Value) {
        let mut body = json!({ "phone": "0712345678" });
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        send(
            &self.app,
            "POST",
            &format!("/orders/{}/pay", self.token),
            None,
            Some(body),
        )
        .await
    }
    async fn status(&self) -> Value {
        send(
            &self.app,
            "POST",
            &format!("/orders/{}/payment", self.token),
            None,
            Some(json!({ "phone": "0712345678" })),
        )
        .await
        .1
    }
    async fn callback(&self, secret: &str, body: Value) -> StatusCode {
        send(
            &self.app,
            "POST",
            &format!("/payments/callback/{secret}"),
            None,
            Some(body),
        )
        .await
        .0
    }
    async fn cb(&self, body: Value) -> StatusCode {
        self.callback(CALLBACK_SECRET, body).await
    }
    async fn checkout_id(&self) -> String {
        sqlx::query_scalar(
            "SELECT checkout_request_id FROM payments ORDER BY created_at DESC LIMIT 1",
        )
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.pool).await.unwrap()
    }
}

fn success_cb(checkout: &str, amount: f64, receipt: &str) -> Value {
    json!({"Body":{"stkCallback":{"MerchantRequestID":"m","CheckoutRequestID":checkout,"ResultCode":0,
        "ResultDesc":"The service request is processed successfully.",
        "CallbackMetadata":{"Item":[{"Name":"Amount","Value":amount},{"Name":"MpesaReceiptNumber","Value":receipt},
            {"Name":"TransactionDate","Value":20261221101500u64},{"Name":"PhoneNumber","Value":254712345678u64}]}}}})
}

fn failed_cb(checkout: &str, code: i32) -> Value {
    json!({"Body":{"stkCallback":{"MerchantRequestID":"m","CheckoutRequestID":checkout,"ResultCode":code,"ResultDesc":"failed"}}})
}

#[sqlx::test]
async fn success_callback_pays_once_even_when_delivered_twice_at_once(pool: PgPool) {
    let fx = fixture(pool, 10, 2).await;
    fx.configure().await;

    let (s, view) = fx.pay(json!({})).await;
    assert_eq!(s, StatusCode::OK, "{view}");
    assert_eq!(
        (view["payment_status"].as_str(), view["can_retry"].as_bool()),
        (Some("pending"), Some(false))
    );
    {
        let pushes = fx.fake.pushes.lock().unwrap();
        assert_eq!((pushes.len(), pushes[0].amount_shillings), (1, 120));
        assert_eq!(
            (pushes[0].shortcode.as_str(), pushes[0].payer_phone.as_str()),
            ("174379", "254712345678")
        );
    }

    let cid = fx.checkout_id().await;
    let (a, b) = tokio::join!(
        fx.cb(success_cb(&cid, 120.0, "NLJ7RT61SV")),
        fx.cb(success_cb(&cid, 120.0, "NLJ7RT61SV"))
    );
    assert_eq!((a, b), (StatusCode::OK, StatusCode::OK));

    assert_eq!(
        fx.count("SELECT COUNT(*) FROM orders WHERE status = 'paid'")
            .await,
        1
    );
    assert_eq!(fx.count("SELECT COUNT(*) FROM payments WHERE status = 'succeeded' AND mpesa_receipt = 'NLJ7RT61SV'").await, 1);
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM order_status_history WHERE to_status = 'paid'")
            .await,
        1
    );
    assert_eq!(fx.count("SELECT COUNT(*) FROM deliveries").await, 1);
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM stock_reservations WHERE status = 'consumed'")
            .await,
        1
    );
    assert_eq!(
        fx.count("SELECT stock_on_hand::bigint FROM product_variants")
            .await,
        8,
        "stock is decremented exactly once"
    );

    let st = fx.status().await;
    assert_eq!(
        (st["order_status"].as_str(), st["mpesa_receipt"].as_str()),
        (Some("paid"), Some("NLJ7RT61SV"))
    );
}

#[sqlx::test]
async fn forged_unknown_and_wrong_amount_callbacks_do_not_pay(pool: PgPool) {
    let fx = fixture(pool, 10, 2).await;
    fx.configure().await;
    fx.pay(json!({})).await;
    let cid = fx.checkout_id().await;

    // wrong secret: 404, nothing changes
    assert_eq!(
        fx.callback("wrong-secret", success_cb(&cid, 120.0, "FORGED00001"))
            .await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM orders WHERE status = 'paid'")
            .await,
        0
    );

    // unknown checkout id: acknowledged, not applied, recorded for an admin
    assert_eq!(
        fx.cb(success_cb("ws_CO_unknown", 120.0, "UNKNOWN00001"))
            .await,
        StatusCode::OK
    );
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM audit_log WHERE action = 'payment.callback_unmatched'")
            .await,
        1
    );
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM orders WHERE status = 'paid'")
            .await,
        0
    );

    // wrong amount: money recorded and flagged, order stays unpaid, stock untouched
    assert_eq!(
        fx.cb(success_cb(&cid, 1.0, "SHORT0000001")).await,
        StatusCode::OK
    );
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM orders WHERE status = 'pending_payment'")
            .await,
        1
    );
    assert_eq!(
        fx.count(
            "SELECT COUNT(*) FROM payments WHERE needs_review AND review_reason = 'amount_mismatch'"
        )
        .await,
        1
    );
    assert_eq!(
        fx.count("SELECT stock_on_hand::bigint FROM product_variants")
            .await,
        10
    );
}

#[sqlx::test]
async fn failed_prompts_can_be_retried_but_only_three_times(pool: PgPool) {
    let fx = fixture(pool, 10, 2).await;
    assert_eq!(
        fx.pay(json!({})).await.0,
        StatusCode::CONFLICT,
        "shop has no M-Pesa account yet"
    );
    fx.configure().await;

    assert_eq!(fx.pay(json!({})).await.0, StatusCode::OK);
    assert_eq!(
        fx.pay(json!({})).await.0,
        StatusCode::CONFLICT,
        "a prompt is already pending"
    );

    let cid = fx.checkout_id().await;
    assert_eq!(fx.cb(failed_cb(&cid, 1032)).await, StatusCode::OK);
    let st = fx.status().await;
    assert_eq!(
        (
            st["payment_status"].as_str(),
            st["can_retry"].as_bool(),
            st["attempts_left"].as_i64()
        ),
        (Some("cancelled"), Some(true), Some(2))
    );
    assert_eq!(
        st["order_status"], "pending_payment",
        "a cancelled prompt never cancels the order"
    );

    assert_eq!(fx.pay(json!({})).await.0, StatusCode::OK);
    fx.cb(failed_cb(&fx.checkout_id().await, 1)).await;
    assert_eq!(fx.pay(json!({})).await.0, StatusCode::OK);
    fx.cb(failed_cb(&fx.checkout_id().await, 2001)).await;

    let (s, _) = fx.pay(json!({})).await;
    assert_eq!(s, StatusCode::CONFLICT, "fourth attempt is refused");
    assert_eq!(fx.status().await["attempts_left"], 0);
}

#[sqlx::test]
async fn can_pay_from_another_number_and_bad_access_is_hidden(pool: PgPool) {
    let fx = fixture(pool, 10, 1).await;
    fx.configure().await;

    let (s, _) = fx.pay(json!({ "pay_with": "not-a-number" })).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    let (s, _) = send(
        &fx.app,
        "POST",
        &format!("/orders/{}/pay", fx.token),
        None,
        Some(json!({ "phone": "0799999999" })),
    )
    .await;
    assert_eq!(
        s,
        StatusCode::NOT_FOUND,
        "wrong order phone looks like no such order"
    );

    assert_eq!(
        fx.pay(json!({ "pay_with": "0722000000" })).await.0,
        StatusCode::OK
    );
    assert_eq!(
        fx.fake.pushes.lock().unwrap()[0].payer_phone,
        "254722000000"
    );
}

#[sqlx::test]
async fn late_payment_is_recorded_flagged_and_not_applied(pool: PgPool) {
    let fx = fixture(pool, 10, 2).await;
    fx.configure().await;
    fx.pay(json!({})).await;
    let cid = fx.checkout_id().await;

    // The order dies before the callback lands.
    sqlx::query("UPDATE orders SET status = 'cancelled'")
        .execute(&fx.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE stock_reservations SET status = 'released'")
        .execute(&fx.pool)
        .await
        .unwrap();

    assert_eq!(
        fx.cb(success_cb(&cid, 120.0, "LATE00000001")).await,
        StatusCode::OK
    );
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM orders WHERE status = 'cancelled'")
            .await,
        1,
        "order stays cancelled"
    );
    assert_eq!(fx.count("SELECT COUNT(*) FROM deliveries").await, 0);
    assert_eq!(
        fx.count("SELECT stock_on_hand::bigint FROM product_variants")
            .await,
        10
    );
    assert_eq!(fx.count("SELECT COUNT(*) FROM payments WHERE status = 'succeeded' AND review_reason = 'order_not_payable'").await, 1);

    let (s, list) = send(
        &fx.app,
        "GET",
        "/admin/payments?problem=true",
        Some(&fx.admin),
        None,
    )
    .await;
    assert_eq!((s, list["total"].as_i64()), (StatusCode::OK, Some(1)));
    let id = list["items"][0]["id"].as_str().unwrap();

    let (s, _) = send(
        &fx.app,
        "POST",
        &format!("/admin/payments/{id}/resolve"),
        Some(&fx.admin),
        Some(json!({ "note": "refunded via M-Pesa" })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (_, after) = send(
        &fx.app,
        "GET",
        "/admin/payments?problem=true",
        Some(&fx.admin),
        None,
    )
    .await;
    assert_eq!(after["total"], 0);
}

#[sqlx::test]
async fn reconciliation_settles_a_payment_whose_callback_never_came(pool: PgPool) {
    let fx = fixture(pool, 10, 2).await;
    fx.configure().await;
    fx.pay(json!({})).await;

    // Too young to query: nothing happens even if Daraja already knows the answer.
    *fx.fake.query_result.lock().unwrap() = Some(QueryResult::Finished {
        code: 0,
        desc: "ok".into(),
    });
    payments::reconcile(&fx.pool, &*fx.fake).await.unwrap();
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM orders WHERE status = 'paid'")
            .await,
        0
    );

    sqlx::query("UPDATE payments SET created_at = now() - interval '2 minutes'")
        .execute(&fx.pool)
        .await
        .unwrap();

    // Daraja says "still processing": stays pending.
    *fx.fake.query_result.lock().unwrap() = None;
    payments::reconcile(&fx.pool, &*fx.fake).await.unwrap();
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM payments WHERE status = 'pending'")
            .await,
        1
    );

    // Daraja says paid: same settlement path as a callback.
    *fx.fake.query_result.lock().unwrap() = Some(QueryResult::Finished {
        code: 0,
        desc: "ok".into(),
    });
    payments::reconcile(&fx.pool, &*fx.fake).await.unwrap();
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM orders WHERE status = 'paid'")
            .await,
        1
    );
    assert_eq!(
        fx.count("SELECT stock_on_hand::bigint FROM product_variants")
            .await,
        8
    );

    // The callback finally arrives: it only fills in the receipt, and changes nothing else.
    let cid = fx.checkout_id().await;
    fx.cb(success_cb(&cid, 120.0, "BACKFILL0001")).await;
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM payments WHERE mpesa_receipt = 'BACKFILL0001'")
            .await,
        1
    );
    assert_eq!(
        fx.count("SELECT stock_on_hand::bigint FROM product_variants")
            .await,
        8
    );
}

#[sqlx::test]
async fn gateway_outage_fails_cleanly_and_does_not_burn_an_attempt(pool: PgPool) {
    let fx = fixture(pool, 10, 2).await;
    fx.configure().await;
    fx.fake
        .fail_next_push
        .store(true, std::sync::atomic::Ordering::SeqCst);

    let (s, body) = fx.pay(json!({})).await;
    assert_eq!(
        (s, body["error"]["code"].as_str()),
        (
            StatusCode::BAD_GATEWAY,
            Some("payment_provider_unavailable")
        )
    );
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM payments WHERE status = 'failed'")
            .await,
        1
    );

    let st = fx.status().await;
    assert_eq!(
        (st["can_retry"].as_bool(), st["attempts_left"].as_i64()),
        (Some(true), Some(3))
    );
    assert_eq!(fx.pay(json!({})).await.0, StatusCode::OK);
}

#[sqlx::test]
async fn mpesa_account_settings_are_admin_only_validated_and_audited(pool: PgPool) {
    let fx = fixture(pool.clone(), 10, 1).await;
    let customer = user_token(&pool, UserRole::Customer).await;
    let uri = "/admin/settings/mpesa";

    let (s, _) = send(
        &fx.app,
        "PATCH",
        uri,
        Some(&customer),
        Some(json!({ "shortcode": "174379" })),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    for bad in [
        json!({ "shortcode": "12ab" }),
        json!({ "kind": "till", "shortcode": "174379" }),
    ] {
        let (s, _) = send(&fx.app, "PATCH", uri, Some(&fx.admin), Some(bad)).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let (s, acct) = send(
        &fx.app,
        "PATCH",
        uri,
        Some(&fx.admin),
        Some(json!({ "kind": "till", "shortcode": "174379", "till_number": "5551234" })),
    )
    .await;
    assert_eq!(
        (s, acct["till_number"].as_str()),
        (StatusCode::OK, Some("5551234"))
    );
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM audit_log WHERE action = 'mpesa_account.updated'")
            .await,
        1
    );
}
