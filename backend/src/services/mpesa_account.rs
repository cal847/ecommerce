use crate::{
    audit,
    error::{AppError, AppResult},
    models::mpesa::{MpesaAccount, MpesaKind, UpdateMpesaAccount},
    repositories::mpesa_account as repo,
};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

pub async fn get(db: &PgPool) -> AppResult<MpesaAccount> {
    repo::get(db).await
}

fn digits(field: &str, v: &str) -> AppResult<String> {
    let v = v.trim();
    if !(5..=7).contains(&v.len()) || !v.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::Validation(format!("{field} must be 5-7 digits")));
    }
    Ok(v.to_string())
}

/// applies a PATCH to the current values and validates the whole result.
pub fn merged(
    before: &MpesaAccount,
    req: &UpdateMpesaAccount,
) -> AppResult<(MpesaKind, String, Option<String>)> {
    let kind = req.kind.unwrap_or(before.kind);
    let shortcode = req
        .shortcode
        .as_deref()
        .or(before.shortcode.as_deref())
        .ok_or_else(|| AppError::Validation("shortcode is required".into()))?;
    let shortcode = digits("shortcode", shortcode)?;
    let till = match kind {
        MpesaKind::Paybill => None,
        MpesaKind::Till => {
            let t = req
                .till_number
                .as_deref()
                .or(before.till_number.as_deref())
                .ok_or_else(|| AppError::Validation("till_number is required for a till".into()))?;
            Some(digits("till_number", t)?)
        }
    };
    Ok((kind, shortcode, till))
}

/// This setting decides where customers' money goes, so it is validated, audited and logged at warn.
pub async fn update(db: &PgPool, admin: Uuid, req: UpdateMpesaAccount) -> AppResult<MpesaAccount> {
    let mut tx = db.begin().await?;
    let before = repo::get(&mut *tx).await?;
    let (kind, shortcode, till) = merged(&before, &req)?;
    let after = repo::set(&mut *tx, kind, &shortcode, till.as_deref()).await?;
    audit::record(
        &mut *tx,
        Some(admin),
        "mpesa_account.updated",
        Some(("settings", "mpesa".to_string())),
        json!({ "before": before, "after": after }),
    )
    .await?;
    tx.commit().await?;
    tracing::warn!(actor = %admin, kind = ?after.kind, "M-Pesa payment destination changed");
    Ok(after)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acct(kind: MpesaKind, sc: Option<&str>, till: Option<&str>) -> MpesaAccount {
        MpesaAccount {
            kind,
            shortcode: sc.map(Into::into),
            till_number: till.map(Into::into),
        }
    }
    fn patch(kind: Option<MpesaKind>, sc: Option<&str>, till: Option<&str>) -> UpdateMpesaAccount {
        UpdateMpesaAccount {
            kind,
            shortcode: sc.map(Into::into),
            till_number: till.map(Into::into),
        }
    }

    #[test]
    fn validation_rules() {
        let empty = acct(MpesaKind::Paybill, None, None);
        assert!(
            merged(&empty, &patch(None, None, None)).is_err(),
            "shortcode required"
        );
        assert!(merged(&empty, &patch(None, Some("12ab"), None)).is_err());
        assert!(
            merged(&empty, &patch(Some(MpesaKind::Till), Some("174379"), None)).is_err(),
            "till needs a number"
        );
        let ok = merged(
            &empty,
            &patch(Some(MpesaKind::Till), Some("174379"), Some("5551234")),
        )
        .unwrap();
        assert_eq!(
            (ok.0, ok.1.as_str(), ok.2.as_deref()),
            (MpesaKind::Till, "174379", Some("5551234"))
        );
        // switching back to paybill drops the till number
        let back = merged(
            &acct(MpesaKind::Till, Some("174379"), Some("5551234")),
            &patch(Some(MpesaKind::Paybill), None, None),
        )
        .unwrap();
        assert_eq!(back.2, None);
    }
}
