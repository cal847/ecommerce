use crate::error::{AppError, AppResult};

pub fn text(field: &str, v: &str, min: usize, max: usize) -> AppResult<String> {
    let v = v.trim();
    let n = v.chars().count();
    if n < min || n > max {
        return Err(AppError::Validation(format!(
            "{field} must be {min}-{max} characters"
        )));
    }
    Ok(v.to_string())
}

/// M-Pesa moves whole shillings, so every money setting must be a multiple of 100.
pub fn validate_shillings(field: &str, cents: i64) -> AppResult<()> {
    if !(0..=100_000_000).contains(&cents) || cents % 100 != 0 {
        return Err(AppError::Validation(format!(
            "{field} must be a whole number of shillings (a multiple of 100)"
        )));
    }
    Ok(())
}
