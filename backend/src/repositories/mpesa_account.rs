use crate::{
    error::AppResult,
    models::mpesa::{MpesaAccount, MpesaKind},
};
use sqlx::PgExecutor;

pub async fn get(db: impl PgExecutor<'_>) -> AppResult<MpesaAccount> {
    Ok(
        sqlx::query_as("SELECT mpesa_kind, mpesa_shortcode, mpesa_till_number FROM shop_settings")
            .fetch_one(db)
            .await?,
    )
}

pub async fn set(
    db: impl PgExecutor<'_>,
    kind: MpesaKind,
    shortcode: &str,
    till: Option<&str>,
) -> AppResult<MpesaAccount> {
    Ok(sqlx::query_as(
        "UPDATE shop_settings SET mpesa_kind = $1, mpesa_shortcode = $2, mpesa_till_number = $3
         RETURNING mpesa_kind, mpesa_shortcode, mpesa_till_number",
    )
    .bind(kind)
    .bind(shortcode)
    .bind(till)
    .fetch_one(db)
    .await?)
}
