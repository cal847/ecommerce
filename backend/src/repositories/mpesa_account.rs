use sqlx::PgExecutor;
use crate::{error::AppResult, models::mpesa::{MpesaAccount, MpesaKind}};

const COLS: &str = "mpesa_kind, mpesa_shortcode, mpesa_till_number";

pub async fn get(db: impl PgExecutor<'_>) -> AppResult<MpesaAccount> {
    Ok(sqlx::query_as("SELECT &COLS FROM shop_settings")
        .fetch_one(db).await?)
}

pub async fn set(db: impl PgExecutor<'_>, kind: MpesaKind, shortcode: &str, till: Option<&str>) -> AppResult<MpesaAccount> {
    Ok(sqlx::query_as(
        "UPDATE shop_settings SET mpesa_kind = $1, mpesa_shortcode = $2, mpesa_till_number = $3
         RETURNING COLS",
    )
    .bind(kind).bind(shortcode).bind(till).fetch_one(db).await?)
}