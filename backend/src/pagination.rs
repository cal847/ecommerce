use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub page: i64,
    pub per_page: i64,
    pub total: i64,
}

/// Untrusted input in, safe values out. Without the caps, per_page=1000000 is a free DoS.
pub fn clamp(page: Option<i64>, per_page: Option<i64>) -> (i64, i64) {
    (
        page.unwrap_or(1).clamp(1, 10_000),
        per_page.unwrap_or(20).clamp(1, 50),
    )
}

/// Escape user text for LIKE/ILIKE so `%` and `_` are literals.
pub fn like_pattern(q: &str) -> String {
    let escaped = q
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}
