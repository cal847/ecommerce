use crate::{
    audit,
    error::{AppError, AppResult},
    models::settings::{ShopSettings, UpdateSettings},
    validation::{text, validate_shillings},
};
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

const COLS: &str = "shop_name, reservation_ttl_minutes, min_order_cents, delivery_fee_cents, free_delivery_threshold_cents";

pub async fn get(conn: &mut PgConnection) -> AppResult<ShopSettings> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {COLS} FROM shop_settings")))
        .fetch_one(conn)
        .await?)
}

/// The only place fees are decided. Region-based fees will replace this function later.
pub fn delivery_fee(subtotal_cents: i64, s: &ShopSettings) -> i64 {
    match s.free_delivery_threshold_cents {
        Some(threshold) if subtotal_cents >= threshold => 0,
        _ => s.delivery_fee_cents,
    }
}

pub async fn update(db: &PgPool, admin: Uuid, req: UpdateSettings) -> AppResult<ShopSettings> {
    let name = req
        .shop_name
        .as_deref()
        .map(|n| text("shop_name", n, 1, 100))
        .transpose()?;
    if let Some(t) = req.reservation_ttl_minutes 
        && !(1..=30).contains(&t) {
            return Err(AppError::Validation(
                "reservation_ttl_minutes must be between 1 and 30".into(),
            ));
        }
    
    for (field, v) in [
        ("min_order_cents", req.min_order_cents),
        ("delivery_fee_cents", req.delivery_fee_cents),
        (
            "free_delivery_threshold_cents",
            req.free_delivery_threshold_cents,
        ),
    ] {
        if let Some(v) = v {
            validate_shillings(field, v)?;
        }
    }

    let mut tx = db.begin().await?;
    let before = get(&mut tx).await?;
    let after: ShopSettings = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "UPDATE shop_settings SET
            shop_name = COALESCE($1, shop_name),
            reservation_ttl_minutes = COALESCE($2, reservation_ttl_minutes),
            min_order_cents = COALESCE($3, min_order_cents),
            delivery_fee_cents = COALESCE($4, delivery_fee_cents),
            free_delivery_threshold_cents = CASE
                WHEN $5::bigint IS NULL THEN free_delivery_threshold_cents
                WHEN $5 = 0 THEN NULL
                ELSE $5 END
         RETURNING {COLS}"
    )))
    .bind(&name)
    .bind(req.reservation_ttl_minutes)
    .bind(req.min_order_cents)
    .bind(req.delivery_fee_cents)
    .bind(req.free_delivery_threshold_cents)
    .fetch_one(&mut *tx)
    .await?;

    audit::record(
        &mut *tx,
        Some(admin),
        "settings.updated",
        Some(("settings", "shop".into())),
        json!({ "before": before, "after": after }),
    )
    .await?;
    tx.commit().await?;
    Ok(after)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(fee: i64, threshold: Option<i64>) -> ShopSettings {
        ShopSettings {
            shop_name: "t".into(),
            reservation_ttl_minutes: 3,
            min_order_cents: 0,
            delivery_fee_cents: fee,
            free_delivery_threshold_cents: threshold,
        }
    }

    #[test]
    fn fee_rules() {
        assert_eq!(delivery_fee(100_000, &s(0, None)), 0); // fees skipped for now
        assert_eq!(delivery_fee(100_000, &s(20_000, None)), 20_000);
        assert_eq!(delivery_fee(499_900, &s(20_000, Some(500_000))), 20_000);
        assert_eq!(delivery_fee(500_000, &s(20_000, Some(500_000))), 0); // waived at the threshold
    }
}
