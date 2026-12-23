//! M-Pesa data shapes: the shop's account, and Daraja callback payloads.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(sqlx::Type, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[sqlx(type_name = "mpesa_kind", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum MpesaKind {
    Paybill,
    Till,
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct MpesaAccount {
    #[sqlx(rename = "mpesa_kind")]
    pub kind: MpesaKind,
    #[sqlx(rename = "mpesa_shortcode")]
    pub shortcode: Option<String>,
    #[sqlx(rename = "mpesa_till_number")]
    pub till_number: Option<String>,
}

/// Absent field = unchanged.
#[derive(Deserialize)]
pub struct UpdateMpesaAccount {
    pub kind: Option<MpesaKind>,
    pub shortcode: Option<String>,
    pub till_number: Option<String>,
}

#[derive(Deserialize)]
pub struct CallbackEnvelope {
    #[serde(rename = "Body")]
    pub body: CallbackBody,
}

#[derive(Deserialize)]
pub struct CallbackBody {
    #[serde(rename = "stkCallback")]
    pub stk_callback: StkCallback,
}

#[derive(Deserialize)]
pub struct StkCallback {
    #[serde(rename = "MerchantRequestID", default)]
    pub merchant_request_id: String,
    #[serde(rename = "CheckoutRequestID", default)]
    pub checkout_request_id: String,
    #[serde(rename = "ResultCode")]
    pub result_code: Value, // a number in callbacks, a string in query responses
    #[serde(rename = "ResultDesc", default)]
    pub result_desc: String,
    #[serde(rename = "CallbackMetadata")]
    pub callback_metadata: Option<CallbackMetadata>,
}

#[derive(Deserialize)]
pub struct CallbackMetadata {
    #[serde(rename = "Item", default)]
    pub items: Vec<MetadataItem>,
}

#[derive(Deserialize)]
pub struct MetadataItem {
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "Value")]
    pub value: Option<Value>,
}

/// Daraja sends result codes as numbers in one place and strings in another.
pub fn as_code(v: &Value) -> Option<i32> {
    v.as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .or_else(|| v.as_str()?.trim().parse().ok())
}
