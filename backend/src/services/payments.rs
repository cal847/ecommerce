//! Payments: initiate an STK push, settle callbacks and query results, reconcile stuck payments.
//! No HTTP types. Daraja is reached only through `MpesaGateway`.

use crate::{
    audit,
    error::{AppError, AppResult},
    models::{
        mpesa::{CallbackEnvelope, StkCallback, as_code},
        order::OrderStatus,
        payment::{Payment, PaymentStatus, PaymentStatusView},
    },
    normalize_phone_no::{mask, normalize},
    pagination::{Page, clamp},
    repositories::{
        deliveries, mpesa_account as account, orders,
        payments::{self as repo, Finalize, NewPayment},
        reservations,
    },
    services::{
        mpesa_client::{GatewayError, MpesaGateway, QueryResult, StkPushRequest, StkQueryRequest},
        orders::Access,
    },
};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use std::sync::Arc;
use uuid::Uuid;

const MAX_ATTEMPTS: i64 = 3;
const PHONE_LIMIT: i64 = 5; // prompts per payer phone per window
const PHONE_WINDOW_MINUTES: i32 = 30;
const HOLD_SECS: f64 = 120.0; // stock stays held at least this long while a prompt is in flight
const RECONCILE_AFTER_SECS: f64 = 45.0;
const GIVE_UP_AFTER_SECS: f64 = 600.0;

// ======================= pure logic =======================

/// What happened, from either a callback or an STK query.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// A query result carries no receipt or amount, hence the Options.
    Paid {
        receipt: Option<String>,
        amount_cents: Option<i64>,
    },
    NotPaid {
        code: i32,
        desc: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewReason {
    OrderNotPayable,
    AmountMismatch,
    LateAfterFailure,
}

impl ReviewReason {
    pub fn as_str(self) -> &'static str {
        match self {
            ReviewReason::OrderNotPayable => "order_not_payable",
            ReviewReason::AmountMismatch => "amount_mismatch",
            ReviewReason::LateAfterFailure => "late_after_failure",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Ignore,
    BackfillReceipt(String),
    Pay {
        receipt: Option<String>,
    },
    /// Money arrived but we must not mark the order paid. An admin has to look.
    PayFlagged {
        receipt: Option<String>,
        reason: ReviewReason,
    },
    Fail(PaymentStatus),
}

pub struct PaymentFacts {
    pub status: PaymentStatus,
    pub amount_cents: i64,
    pub has_receipt: bool,
}

pub fn status_for_code(code: i32) -> PaymentStatus {
    match code {
        1032 => PaymentStatus::Cancelled,
        1037 => PaymentStatus::TimedOut,
        _ => PaymentStatus::Failed,
    }
}

pub fn decide(p: &PaymentFacts, order: OrderStatus, outcome: &Outcome) -> Decision {
    use PaymentStatus::*;
    match (p.status, outcome) {
        (
            Pending,
            Outcome::Paid {
                receipt,
                amount_cents,
            },
        ) => {
            if amount_cents.is_some_and(|a| a != p.amount_cents) {
                Decision::PayFlagged {
                    receipt: receipt.clone(),
                    reason: ReviewReason::AmountMismatch,
                }
            } else if order != OrderStatus::PendingPayment {
                Decision::PayFlagged {
                    receipt: receipt.clone(),
                    reason: ReviewReason::OrderNotPayable,
                }
            } else {
                Decision::Pay {
                    receipt: receipt.clone(),
                }
            }
        }
        (Pending, Outcome::NotPaid { code, .. }) => Decision::Fail(status_for_code(*code)),
        (
            Succeeded,
            Outcome::Paid {
                receipt: Some(r), ..
            },
        ) if !p.has_receipt => Decision::BackfillReceipt(r.clone()),
        (Succeeded, _) => Decision::Ignore, // duplicates, and a late "failed" never undoes a success
        (Failed | Cancelled | TimedOut, Outcome::Paid { receipt, .. }) => Decision::PayFlagged {
            receipt: receipt.clone(),
            reason: ReviewReason::LateAfterFailure,
        },
        (Failed | Cancelled | TimedOut, Outcome::NotPaid { .. }) => Decision::Ignore,
    }
}

pub struct ParsedCallback {
    pub merchant_request_id: String,
    pub checkout_request_id: String,
    pub outcome: Outcome,
}

fn meta<'a>(cb: &'a StkCallback, name: &str) -> Option<&'a Value> {
    cb.callback_metadata
        .as_ref()?
        .items
        .iter()
        .find(|i| i.name == name)?
        .value
        .as_ref()
}

pub fn parse_callback(body: &Value) -> Option<ParsedCallback> {
    let cb = serde_json::from_value::<CallbackEnvelope>(body.clone())
        .ok()?
        .body
        .stk_callback;
    let code = as_code(&cb.result_code)?;
    if cb.checkout_request_id.is_empty() || cb.checkout_request_id.len() > 100 {
        return None;
    }
    let outcome = if code == 0 {
        Outcome::Paid {
            receipt: meta(&cb, "MpesaReceiptNumber")
                .and_then(Value::as_str)
                .map(str::to_string),
            amount_cents: meta(&cb, "Amount")
                .and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse::<f64>().ok()))
                .map(|a| (a * 100.0).round() as i64),
        }
    } else {
        Outcome::NotPaid {
            code,
            desc: cb.result_desc.clone(),
        }
    };
    Some(ParsedCallback {
        merchant_request_id: cb.merchant_request_id,
        checkout_request_id: cb.checkout_request_id,
        outcome,
    })
}

pub fn message_for(status: PaymentStatus, code: Option<i32>, needs_review: bool) -> &'static str {
    match status {
        PaymentStatus::Pending => {
            "Check your phone and enter your M-Pesa PIN to complete the payment."
        }
        PaymentStatus::Succeeded if needs_review => {
            "We received your payment and are confirming it. Contact the shop if this takes long."
        }
        PaymentStatus::Succeeded => "Payment received. Thank you!",
        PaymentStatus::Cancelled => "You cancelled the payment.",
        PaymentStatus::TimedOut => "The payment prompt timed out.",
        PaymentStatus::Failed => match code {
            Some(1) => "Insufficient M-Pesa balance.",
            Some(2001) => "Wrong M-Pesa PIN entered.",
            _ => "The payment did not go through.",
        },
    }
}

// ======================= initiate / status =======================

async fn find_order_id(conn: &mut PgConnection, token: Uuid, access: &Access) -> AppResult<Uuid> {
    let id = match access {
        Access::Owner(user) => orders::find_id_for_owner(&mut *conn, token, *user).await?,
        Access::Phone(phone) => orders::find_id_for_phone(&mut *conn, token, phone).await?,
    };
    id.ok_or(AppError::NotFound("order"))
}

async fn build_view(conn: &mut PgConnection, order_id: Uuid) -> AppResult<PaymentStatusView> {
    let order = orders::find(&mut *conn, order_id)
        .await?
        .ok_or(AppError::NotFound("order"))?;
    let latest = repo::latest_for_order(&mut *conn, order_id).await?;
    let sent = repo::count_sent_for_order(&mut *conn, order_id).await?;
    let live = reservations::has_live(&mut *conn, order_id).await?;
    let expires = reservations::latest_expiry(&mut *conn, order_id).await?;

    let pending = latest
        .as_ref()
        .is_some_and(|p| p.status == PaymentStatus::Pending);
    let attempts_left = (MAX_ATTEMPTS - sent).max(0);
    let open = order.status == OrderStatus::PendingPayment;
    Ok(PaymentStatusView {
        order_status: order.status,
        payment_status: latest.as_ref().map(|p| p.status),
        amount_cents: order.total_cents,
        mpesa_receipt: latest
            .as_ref()
            .filter(|p| p.status == PaymentStatus::Succeeded)
            .and_then(|p| p.mpesa_receipt.clone()),
        message: latest
            .as_ref()
            .map(|p| message_for(p.status, p.result_code, p.needs_review).to_string()),
        can_retry: open && !pending && live && attempts_left > 0,
        attempts_left,
        payment_expires_at: if open { expires } else { None },
    })
}

pub async fn status(db: &PgPool, token: Uuid, access: Access) -> AppResult<PaymentStatusView> {
    let mut conn = db.acquire().await?;
    let id = find_order_id(&mut conn, token, &access).await?;
    build_view(&mut conn, id).await
}

pub async fn initiate(
    db: &PgPool,
    gateway: Arc<dyn MpesaGateway>,
    token: Uuid,
    access: Access,
    pay_with: Option<String>,
) -> AppResult<PaymentStatusView> {
    let payer = pay_with
        .as_deref()
        .map(|p| normalize(p).ok_or_else(|| AppError::Validation("invalid phone number".into())))
        .transpose()?;

    let mut tx = db.begin().await?;
    let order_id = find_order_id(&mut tx, token, &access).await?;
    let order = orders::find_for_update(&mut tx, order_id)
        .await?
        .ok_or(AppError::NotFound("order"))?;

    if order.status != OrderStatus::PendingPayment {
        return Err(AppError::Conflict(format!(
            "this order is {:?} and cannot be paid",
            order.status
        )));
    }
    if !reservations::has_live(&mut *tx, order.id).await? {
        return Err(AppError::Conflict(
            "the payment window has closed; please place the order again".into(),
        ));
    }
    if repo::has_pending(&mut *tx, order.id).await? {
        return Err(AppError::Conflict(
            "a payment is already in progress; check your phone".into(),
        ));
    }
    if repo::count_sent_for_order(&mut *tx, order.id).await? >= MAX_ATTEMPTS {
        return Err(AppError::Conflict(
            "too many payment attempts for this order; please place a new order".into(),
        ));
    }
    let phone = payer.unwrap_or_else(|| order.customer_phone.clone());
    if repo::count_recent_for_phone(&mut *tx, &phone, PHONE_WINDOW_MINUTES).await? >= PHONE_LIMIT {
        return Err(AppError::TooManyRequests {
            retry_after_secs: 600,
        });
    }
    if order.total_cents < 100 || order.total_cents % 100 != 0 {
        return Err(AppError::Internal(anyhow::anyhow!(
            "order {} has a non-shilling total",
            order.id
        )));
    }

    let acct = account::get(&mut *tx).await?;
    let not_set_up =
        || AppError::Conflict("online payments are not set up for this shop yet".into());
    let shortcode = acct.shortcode.as_deref().ok_or_else(not_set_up)?;
    if acct.kind == crate::models::mpesa::MpesaKind::Till && acct.till_number.is_none() {
        return Err(not_set_up());
    }

    let payment = repo::insert(
        &mut *tx,
        &NewPayment {
            order_id: order.id,
            phone: &phone,
            amount_cents: order.total_cents,
            kind: acct.kind,
            shortcode,
            till_number: acct.till_number.as_deref(),
        },
    )
    .await
    .map_err(|e| match e {
        AppError::Db(db) => {
            AppError::on_unique(db, "a payment is already in progress; check your phone")
        }
        other => other,
    })?;
    reservations::extend(&mut *tx, order.id, HOLD_SECS).await?;
    tx.commit().await?;

    // The prompt is sent from a spawned task: if the client disconnects, the handler future is
    // dropped, and we must never stop between "Daraja accepted" and "we saved the request ids".
    let task = tokio::spawn({
        let (db, payment, order_number) = (db.clone(), payment, order.order_number);
        async move { send_prompt(&db, gateway.as_ref(), &payment, &phone, order_number).await }
    });
    task.await.map_err(|e| AppError::Internal(e.into()))??;

    let mut conn = db.acquire().await?;
    build_view(&mut conn, order_id).await
}

async fn send_prompt(
    db: &PgPool,
    gateway: &dyn MpesaGateway,
    payment: &Payment,
    payer: &str,
    order_number: i64,
) -> AppResult<()> {
    let req = StkPushRequest {
        kind: payment.kind,
        shortcode: payment.shortcode.clone(),
        till_number: payment.till_number.clone(),
        amount_shillings: payment.amount_cents / 100,
        payer_phone: payer.to_string(),
        account_ref: format!("ORD{order_number}"),
        description: "Order payment".into(),
    };
    match gateway.stk_push(req).await {
        Ok(accepted) => {
            repo::set_request_ids(
                db,
                payment.id,
                &accepted.merchant_request_id,
                &accepted.checkout_request_id,
            )
            .await?;
            tracing::info!(payment_id = %payment.id, order_id = %payment.order_id, amount_kes = payment.amount_cents / 100,
                payer = %mask(payer), checkout_request_id = %accepted.checkout_request_id, "STK push sent");
            Ok(())
        }
        Err(GatewayError::Rejected(reason)) => {
            fail_unsent(db, payment.id, &reason).await;
            tracing::warn!(payment_id = %payment.id, reason = %reason, "M-Pesa rejected the STK push");
            Err(AppError::Validation("M-Pesa could not send the prompt. Check that the number is a valid M-Pesa line and try again.".into()))
        }
        Err(GatewayError::Unavailable(reason)) => {
            fail_unsent(db, payment.id, &reason).await;
            tracing::error!(payment_id = %payment.id, reason = %reason, "M-Pesa unreachable or misconfigured");
            Err(AppError::BadGateway(
                "M-Pesa is not responding right now. Please try again in a moment.".into(),
            ))
        }
    }
}

async fn fail_unsent(db: &PgPool, id: Uuid, reason: &str) {
    let done = repo::finalize(
        db,
        id,
        &Finalize {
            status: PaymentStatus::Failed,
            result_code: None,
            result_desc: Some(reason),
            receipt: None,
            raw: None,
            review_reason: None,
        },
    )
    .await;
    if let Err(e) = done {
        tracing::error!(payment_id = %id, error = ?e, "could not mark an unsent payment as failed");
    }
}

// ======================= settle (callbacks + reconciliation) =======================

#[derive(Debug, PartialEq, Eq)]
pub enum Settled {
    Unmatched,
    Ignored,
    Paid,
    Flagged(ReviewReason),
    Failed(PaymentStatus),
}

/// The single place a payment result is applied. Callbacks and STK queries both come through here.
/// Lock order is order, then payment, the same as `initiate`, so the two can't deadlock.
pub async fn settle(
    db: &PgPool,
    checkout_id: &str,
    outcome: &Outcome,
    raw: Option<&Value>,
) -> AppResult<Settled> {
    let mut tx = db.begin().await?;
    let Some(found) = repo::find_by_checkout_id(&mut *tx, checkout_id).await? else {
        return Ok(Settled::Unmatched);
    };
    let order = orders::find_for_update(&mut tx, found.order_id)
        .await?
        .ok_or(AppError::NotFound("order"))?;
    let payment = repo::find_for_update(&mut *tx, found.id)
        .await?
        .ok_or(AppError::NotFound("payment"))?;

    let facts = PaymentFacts {
        status: payment.status,
        amount_cents: payment.amount_cents,
        has_receipt: payment.mpesa_receipt.is_some(),
    };
    match decide(&facts, order.status, outcome) {
        Decision::Ignore => Ok(Settled::Ignored),

        Decision::BackfillReceipt(receipt) => {
            repo::set_receipt_if_missing(&mut *tx, payment.id, &receipt).await?;
            tx.commit().await?;
            Ok(Settled::Ignored)
        }

        Decision::Fail(status) => {
            let (code, desc) = match outcome {
                Outcome::NotPaid { code, desc } => (Some(*code), Some(desc.as_str())),
                Outcome::Paid { .. } => (None, None),
            };
            repo::finalize(
                &mut *tx,
                payment.id,
                &Finalize {
                    status,
                    result_code: code,
                    result_desc: desc,
                    receipt: None,
                    raw,
                    review_reason: None,
                },
            )
            .await?;
            tx.commit().await?;
            tracing::info!(payment_id = %payment.id, order_id = %order.id, status = ?status, code = ?code, "payment did not complete");
            Ok(Settled::Failed(status))
        }

        Decision::Pay { receipt } => {
            repo::finalize(
                &mut *tx,
                payment.id,
                &Finalize {
                    status: PaymentStatus::Succeeded,
                    result_code: Some(0),
                    result_desc: Some("Payment received"),
                    receipt: receipt.as_deref(),
                    raw,
                    review_reason: None,
                },
            )
            .await?;
            orders::set_status(&mut tx, order.id, OrderStatus::Paid).await?;
            orders::insert_order_history(
                &mut *tx,
                order.id,
                Some(OrderStatus::PendingPayment),
                OrderStatus::Paid,
                None,
                Some("M-Pesa payment received"),
            )
            .await?;

            // Same lock order as checkout (variants by id) so the two can't deadlock.
            let mut consumed = reservations::consume_for_order(&mut *tx, order.id).await?;
            consumed.sort_by_key(|(variant, _)| *variant);
            for (variant, qty) in consumed {
                orders::decrement_stock(&mut *tx, variant, qty).await?;
            }
            deliveries::create_unassigned(&mut *tx, order.id).await?;
            tx.commit().await?;

            tracing::info!(payment_id = %payment.id, order_id = %order.id, order_number = order.order_number,
                receipt = receipt.as_deref().unwrap_or("pending"), amount_kes = payment.amount_cents / 100, "payment succeeded");
            Ok(Settled::Paid)
        }

        Decision::PayFlagged { receipt, reason } => {
            repo::finalize(
                &mut *tx,
                payment.id,
                &Finalize {
                    status: PaymentStatus::Succeeded,
                    result_code: Some(0),
                    result_desc: Some("Payment received (needs review)"),
                    receipt: receipt.as_deref(),
                    raw,
                    review_reason: Some(reason.as_str()),
                },
            )
            .await?;
            audit::record(&mut *tx, None, "payment.needs_review", Some(("payment", payment.id.to_string())),
                json!({ "order_id": order.id, "reason": reason.as_str(), "receipt": receipt, "amount_cents": payment.amount_cents })).await?;
            tx.commit().await?;
            tracing::warn!(payment_id = %payment.id, order_id = %order.id, reason = reason.as_str(),
                "money received but the order was not marked paid; needs a manual refund or review");
            Ok(Settled::Flagged(reason))
        }
    }
}

/// Daraja calls this. It never fails the caller: whatever goes wrong here, reconciliation picks it up.
pub async fn handle_callback(db: &PgPool, body: Value) -> AppResult<Settled> {
    let Some(cb) = parse_callback(&body) else {
        tracing::warn!("malformed M-Pesa callback ignored");
        return Ok(Settled::Ignored);
    };
    let settled = settle(db, &cb.checkout_request_id, &cb.outcome, Some(&body)).await?;
    if settled == Settled::Unmatched
        && let Outcome::Paid {
            receipt,
            amount_cents,
        } = &cb.outcome
    {
        tracing::warn!(checkout_request_id = %cb.checkout_request_id, "successful M-Pesa callback matched no payment");
        audit::record(
            db,
            None,
            "payment.callback_unmatched",
            None,
            json!({
                "merchant_request_id": cb.merchant_request_id,
                "checkout_request_id": cb.checkout_request_id,
                "receipt": receipt, "amount_cents": amount_cents,
            }),
        )
        .await?;
    }

    Ok(settled)
}

/// Run every 30s. Asks Daraja about payments whose callback hasn't arrived.
pub async fn reconcile(db: &PgPool, gateway: &dyn MpesaGateway) -> AppResult<()> {
    for p in repo::list_stale_pending(db, RECONCILE_AFTER_SECS, GIVE_UP_AFTER_SECS, 50).await? {
        let Some(checkout_id) = p.checkout_request_id.as_deref() else {
            continue;
        };
        // Stock stays held while we wait, so a late success can always be honoured.
        reservations::extend(db, p.order_id, HOLD_SECS).await?;

        let query = StkQueryRequest {
            shortcode: p.shortcode.clone(),
            checkout_request_id: checkout_id.to_string(),
        };
        match gateway.stk_query(query).await {
            Ok(QueryResult::Processing) => {}
            Ok(QueryResult::Finished { code, desc }) => {
                let outcome = if code == 0 {
                    Outcome::Paid {
                        receipt: None,
                        amount_cents: None,
                    }
                } else {
                    Outcome::NotPaid { code, desc }
                };
                if let Err(e) = settle(db, checkout_id, &outcome, None).await {
                    tracing::error!(payment_id = %p.id, error = ?e, "could not apply STK query result");
                }
            }
            Err(e) => {
                tracing::warn!(payment_id = %p.id, error = %e, "STK query failed; will retry")
            }
        }
    }
    let gave_up = repo::time_out_ancient(db, GIVE_UP_AFTER_SECS).await?;
    if gave_up > 0 {
        tracing::warn!(
            count = gave_up,
            "payments got no result in time and were flagged for review"
        );
    }
    Ok(())
}

// ======================= admin =======================

pub async fn admin_list(
    db: &PgPool,
    filter: repo::Filter,
    page: Option<i64>,
    per_page: Option<i64>,
) -> AppResult<Page<Payment>> {
    let (page, per_page) = clamp(page, per_page);
    let mut conn = db.acquire().await?;
    let (items, total) = repo::list(&mut conn, &filter, per_page, (page - 1) * per_page).await?;
    Ok(Page {
        items,
        page,
        per_page,
        total,
    })
}

/// The shop refunded manually (or decided no action is needed): clear the flag, keep the evidence.
pub async fn resolve_review(
    db: &PgPool,
    admin: Uuid,
    id: Uuid,
    note: Option<String>,
) -> AppResult<Payment> {
    let note = note
        .map(|n| n.trim().chars().take(500).collect::<String>())
        .filter(|n| !n.is_empty());
    let mut tx = db.begin().await?;
    let payment = repo::resolve_review(&mut *tx, id)
        .await?
        .ok_or(AppError::NotFound("flagged payment"))?;
    audit::record(
        &mut *tx,
        Some(admin),
        "payment.review_resolved",
        Some(("payment", id.to_string())),
        json!({ "reason": payment.review_reason, "note": note }),
    )
    .await?;
    tx.commit().await?;
    Ok(payment)
}

#[cfg(test)]
mod tests {
    use super::*;
    use PaymentStatus::*;

    fn facts(status: PaymentStatus, has_receipt: bool) -> PaymentFacts {
        PaymentFacts {
            status,
            amount_cents: 12_000,
            has_receipt,
        }
    }
    fn paid(amount: Option<i64>) -> Outcome {
        Outcome::Paid {
            receipt: Some("ABC123".into()),
            amount_cents: amount,
        }
    }
    fn not_paid(code: i32) -> Outcome {
        Outcome::NotPaid {
            code,
            desc: "x".into(),
        }
    }
    const OPEN: OrderStatus = OrderStatus::PendingPayment;

    #[test]
    fn success_pays_the_order() {
        assert_eq!(
            decide(&facts(Pending, false), OPEN, &paid(Some(12_000))),
            Decision::Pay {
                receipt: Some("ABC123".into())
            }
        );
        // STK query results carry no amount: accepted as is
        assert!(matches!(
            decide(
                &facts(Pending, false),
                OPEN,
                &Outcome::Paid {
                    receipt: None,
                    amount_cents: None
                }
            ),
            Decision::Pay { .. }
        ));
    }

    #[test]
    fn money_that_cannot_be_applied_is_flagged() {
        assert!(matches!(
            decide(&facts(Pending, false), OPEN, &paid(Some(100))),
            Decision::PayFlagged {
                reason: ReviewReason::AmountMismatch,
                ..
            }
        ));
        assert!(matches!(
            decide(
                &facts(Pending, false),
                OrderStatus::Cancelled,
                &paid(Some(12_000))
            ),
            Decision::PayFlagged {
                reason: ReviewReason::OrderNotPayable,
                ..
            }
        ));
        assert!(matches!(
            decide(&facts(TimedOut, false), OPEN, &paid(None)),
            Decision::PayFlagged {
                reason: ReviewReason::LateAfterFailure,
                ..
            }
        ));
    }

    #[test]
    fn duplicates_never_pay_twice() {
        assert_eq!(
            decide(
                &facts(Succeeded, true),
                OrderStatus::Paid,
                &paid(Some(12_000))
            ),
            Decision::Ignore
        );
        assert_eq!(
            decide(&facts(Succeeded, true), OrderStatus::Paid, &not_paid(1032)),
            Decision::Ignore
        );
        assert_eq!(
            decide(
                &facts(Succeeded, false),
                OrderStatus::Paid,
                &paid(Some(12_000))
            ),
            Decision::BackfillReceipt("ABC123".into())
        );
    }

    #[test]
    fn failure_codes() {
        assert_eq!(
            decide(&facts(Pending, false), OPEN, &not_paid(1032)),
            Decision::Fail(Cancelled)
        );
        assert_eq!(
            decide(&facts(Pending, false), OPEN, &not_paid(1037)),
            Decision::Fail(TimedOut)
        );
        assert_eq!(
            decide(&facts(Pending, false), OPEN, &not_paid(1)),
            Decision::Fail(Failed)
        );
        assert_eq!(
            decide(&facts(Failed, false), OPEN, &not_paid(1032)),
            Decision::Ignore
        );
    }

    #[test]
    fn parses_success_and_failure_callbacks() {
        let ok = json!({"Body":{"stkCallback":{"MerchantRequestID":"m","CheckoutRequestID":"ws_CO_1","ResultCode":0,
            "ResultDesc":"ok","CallbackMetadata":{"Item":[
                {"Name":"Amount","Value":120.0},{"Name":"MpesaReceiptNumber","Value":"NLJ7RT61SV"},
                {"Name":"PhoneNumber","Value":254712345678u64}]}}}});
        let p = parse_callback(&ok).unwrap();
        assert_eq!(p.checkout_request_id, "ws_CO_1");
        assert_eq!(
            p.outcome,
            Outcome::Paid {
                receipt: Some("NLJ7RT61SV".into()),
                amount_cents: Some(12_000)
            }
        );

        let failed = json!({"Body":{"stkCallback":{"MerchantRequestID":"m","CheckoutRequestID":"ws_CO_2","ResultCode":1032,"ResultDesc":"cancelled"}}});
        assert_eq!(
            parse_callback(&failed).unwrap().outcome,
            Outcome::NotPaid {
                code: 1032,
                desc: "cancelled".into()
            }
        );

        assert!(parse_callback(&json!({"nope": 1})).is_none());
    }

    #[test]
    fn customer_messages() {
        assert_eq!(
            message_for(Failed, Some(1), false),
            "Insufficient M-Pesa balance."
        );
        assert!(message_for(Succeeded, Some(0), true).contains("confirming"));
    }
}
