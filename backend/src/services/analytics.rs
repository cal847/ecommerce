//! Read-only reporting. Dates are Nairobi calendar days. No HTTP types.
use crate::{
    error::{AppError, AppResult},
    models::{analytics::*, order::OrderStatus},
    pagination::{Page, clamp},
    repositories::analytics as repo,
    services::settings,
};
use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, TimeZone, Utc};
use sqlx::PgPool;

const TIMEZONE: &str = "Africa/Nairobi";
const MAX_RANGE_DAYS: i64 = 366;
const ALL_STATUSES: [OrderStatus; 6] = [
    OrderStatus::PendingPayment,
    OrderStatus::Paid,
    OrderStatus::Processing,
    OrderStatus::OutForDelivery,
    OrderStatus::Delivered,
    OrderStatus::Cancelled,
];

// ======================= pure date logic =======================

/// Kenya has no daylight saving, so a fixed +03:00 offset is exact.
fn eat() -> FixedOffset {
    FixedOffset::east_opt(3 * 3600).expect("valid offset")
}

pub fn today() -> NaiveDate {
    Utc::now().with_timezone(&eat()).date_naive()
}

/// Midnight Nairobi at the start of `d`, as a UTC instant.
pub fn day_start_utc(d: NaiveDate) -> DateTime<Utc> {
    eat()
        .from_local_datetime(&d.and_hms_opt(0, 0, 0).expect("valid time"))
        .single()
        .expect("fixed offsets have no gaps")
        .with_timezone(&Utc)
}

pub fn align_start(g: Granularity, d: NaiveDate) -> NaiveDate {
    match g {
        Granularity::Day => d,
        Granularity::Week => d - Duration::days(d.weekday().num_days_from_monday() as i64), // Monday
        Granularity::Month => d.with_day(1).expect("day 1 exists"),
        Granularity::Year => NaiveDate::from_ymd_opt(d.year(), 1, 1).expect("1 January exists"),
    }
}

fn bucket_count(g: Granularity, from: NaiveDate, to: NaiveDate) -> i64 {
    match g {
        Granularity::Day => (to - from).num_days() + 1,
        Granularity::Week => (to - from).num_days() / 7 + 1, // `from` is already a Monday
        Granularity::Month => {
            ((to.year() - from.year()) * 12 + to.month() as i32 - from.month() as i32 + 1) as i64
        }
        Granularity::Year => (to.year() - from.year() + 1) as i64,
    }
}

fn max_buckets(g: Granularity) -> i64 {
    match g {
        Granularity::Day => 366,
        Granularity::Week => 157,
        Granularity::Month => 60,
        Granularity::Year => 20,
    }
}

fn default_span_days(g: Granularity) -> i64 {
    match g {
        Granularity::Day => 29,       // the last 30 days
        Granularity::Week => 83,      // about 12 weeks
        Granularity::Month => 364,    // about 12 months
        Granularity::Year => 4 * 365, // about 5 years
    }
}

pub fn resolve_series(
    g: Granularity,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    today: NaiveDate,
) -> AppResult<(NaiveDate, NaiveDate)> {
    let to = to.unwrap_or(today).min(today);
    let from = from.unwrap_or_else(|| to - Duration::days(default_span_days(g)));
    if from > to {
        return Err(AppError::Validation(
            "'from' must not be after 'to' (and 'to' cannot be in the future)".into(),
        ));
    }
    let from = align_start(g, from);
    let n = bucket_count(g, from, to);
    if n > max_buckets(g) {
        return Err(AppError::Validation(format!(
            "that range has {n} {unit}s; the maximum is {max}",
            unit = g.unit(),
            max = max_buckets(g)
        )));
    }
    Ok((from, to))
}

/// A plain date range (no buckets), defaulting to the last 30 days.
pub fn resolve_range(
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    today: NaiveDate,
) -> AppResult<(NaiveDate, NaiveDate)> {
    let to = to.unwrap_or(today).min(today);
    let from = from.unwrap_or_else(|| to - Duration::days(29));
    if from > to {
        return Err(AppError::Validation(
            "'from' must not be after 'to' (and 'to' cannot be in the future)".into(),
        ));
    }
    if (to - from).num_days() + 1 > MAX_RANGE_DAYS {
        return Err(AppError::Validation(format!(
            "the range can be at most {MAX_RANGE_DAYS} days"
        )));
    }
    Ok((from, to))
}

/// [start of `from`, start of the day after `to`) as UTC instants.
fn instants(from: NaiveDate, to: NaiveDate) -> (DateTime<Utc>, DateTime<Utc>) {
    (day_start_utc(from), day_start_utc(to + Duration::days(1)))
}

// ======================= operations =======================

pub async fn revenue(
    db: &PgPool,
    g: Granularity,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
) -> AppResult<RevenueReport> {
    let (from, to) = resolve_series(g, from, to, today())?;
    let (start, end) = instants(from, to);
    let points = repo::revenue_series(db, g.unit(), start, end, from, to).await?;

    let mut totals = RevenueTotals::default();
    for p in &points {
        totals.orders += p.orders;
        totals.revenue_cents += p.revenue_cents;
        totals.goods_cents += p.goods_cents;
        totals.delivery_cents += p.delivery_cents;
    }
    totals.average_order_cents = if totals.orders > 0 {
        totals.revenue_cents / totals.orders
    } else {
        0
    };
    Ok(RevenueReport {
        granularity: g,
        from,
        to,
        timezone: TIMEZONE,
        totals,
        points,
    })
}

pub async fn top_products(
    db: &PgPool,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    group: TopGroup,
    sort: TopSort,
    limit: Option<i64>,
) -> AppResult<TopProductsReport> {
    let (from, to) = resolve_range(from, to, today())?;
    let (start, end) = instants(from, to);
    let items = repo::top_products(
        db,
        group,
        sort,
        start,
        end,
        limit.unwrap_or(10).clamp(1, 50),
    )
    .await?;
    Ok(TopProductsReport { from, to, items })
}

pub async fn orders_by_status(
    db: &PgPool,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
) -> AppResult<OrdersByStatus> {
    let (from, to) = resolve_range(from, to, today())?;
    let (start, end) = instants(from, to);
    let found = repo::status_counts(db, start, end).await?;
    let statuses: Vec<StatusCount> = ALL_STATUSES
        .iter()
        .map(|s| StatusCount {
            status: *s,
            count: found.iter().find(|(f, _)| f == s).map_or(0, |(_, c)| *c),
        })
        .collect();
    let total = statuses.iter().map(|s| s.count).sum();
    Ok(OrdersByStatus {
        from,
        to,
        total,
        statuses,
    })
}

pub async fn low_stock(
    db: &PgPool,
    threshold: Option<i32>,
    page: Option<i64>,
    per_page: Option<i64>,
) -> AppResult<LowStockReport> {
    let (page, per_page) = clamp(page, per_page);
    let mut conn = db.acquire().await?;
    let threshold = match threshold {
        Some(t) if !(0..=100_000).contains(&t) => {
            return Err(AppError::Validation(
                "threshold must be between 0 and 100,000".into(),
            ));
        }
        Some(t) => t,
        None => settings::get(&mut conn).await?.low_stock_threshold,
    };
    let (items, total) =
        repo::low_stock(&mut conn, threshold, per_page, (page - 1) * per_page).await?;
    Ok(LowStockReport {
        threshold,
        page: Page {
            items,
            page,
            per_page,
            total,
        },
    })
}

pub async fn overview(db: &PgPool) -> AppResult<Overview> {
    let today = today();
    let tomorrow = day_start_utc(today + Duration::days(1));
    let mut conn = db.acquire().await?;
    let threshold = settings::get(&mut conn).await?.low_stock_threshold;

    let (t_orders, t_rev) = repo::revenue_total(&mut *conn, day_start_utc(today), tomorrow).await?;
    let (m_orders, m_rev) = repo::revenue_total(
        &mut *conn,
        day_start_utc(align_start(Granularity::Month, today)),
        tomorrow,
    )
    .await?;
    Ok(Overview {
        today: PeriodTotals {
            orders: t_orders,
            revenue_cents: t_rev,
        },
        this_month: PeriodTotals {
            orders: m_orders,
            revenue_cents: m_rev,
        },
        pending_payment_orders: repo::pending_payment_count(&mut *conn).await?,
        low_stock_count: repo::low_stock_count(&mut *conn, threshold).await?,
        low_stock_threshold: threshold,
        payments_needing_review: repo::review_summary(&mut *conn).await?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Granularity::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn ranges_round_down_to_the_bucket_start() {
        assert_eq!(align_start(Day, d(2026, 3, 11)), d(2026, 3, 11));
        assert_eq!(align_start(Week, d(2026, 3, 11)), d(2026, 3, 9)); // a Wednesday -> its Monday
        assert_eq!(align_start(Week, d(2026, 3, 9)), d(2026, 3, 9));
        assert_eq!(align_start(Month, d(2026, 3, 11)), d(2026, 3, 1));
        assert_eq!(align_start(Year, d(2026, 3, 11)), d(2026, 1, 1));
    }

    #[test]
    fn counts_buckets() {
        assert_eq!(bucket_count(Day, d(2026, 3, 1), d(2026, 3, 10)), 10);
        assert_eq!(bucket_count(Week, d(2026, 3, 9), d(2026, 3, 15)), 1);
        assert_eq!(bucket_count(Week, d(2026, 3, 9), d(2026, 3, 16)), 2);
        assert_eq!(bucket_count(Month, d(2025, 11, 1), d(2026, 2, 10)), 4);
        assert_eq!(bucket_count(Year, d(2025, 1, 1), d(2026, 6, 1)), 2);
    }

    #[test]
    fn a_nairobi_day_starts_at_21_00_utc_the_evening_before() {
        assert_eq!(
            day_start_utc(d(2026, 3, 11)),
            "2026-03-10T21:00:00Z".parse::<DateTime<Utc>>().unwrap()
        );
    }

    #[test]
    fn series_ranges() {
        let today = d(2026, 3, 20);
        assert_eq!(
            resolve_series(Day, None, None, today).unwrap(),
            (d(2026, 2, 19), today)
        );
        // the end is clamped to today
        assert_eq!(
            resolve_series(Day, Some(d(2026, 3, 1)), Some(d(2026, 4, 1)), today).unwrap(),
            (d(2026, 3, 1), today)
        );
        // a week range starts on the Monday
        assert_eq!(
            resolve_series(Week, Some(d(2026, 3, 11)), Some(d(2026, 3, 15)), today)
                .unwrap()
                .0,
            d(2026, 3, 9)
        );
        assert!(resolve_series(Day, Some(d(2026, 3, 10)), Some(d(2026, 3, 1)), today).is_err());
        assert!(
            resolve_series(Day, Some(d(2025, 1, 1)), None, today).is_err(),
            "over 366 days"
        );
        assert!(
            resolve_series(Day, Some(d(2026, 4, 1)), None, today).is_err(),
            "entirely in the future"
        );
        assert!(
            resolve_series(Month, Some(d(2020, 1, 1)), None, today).is_err(),
            "over 60 months"
        );
    }

    #[test]
    fn plain_ranges() {
        let today = d(2026, 3, 20);
        assert_eq!(
            resolve_range(None, None, today).unwrap(),
            (d(2026, 2, 19), today)
        );
        assert!(resolve_range(Some(d(2024, 1, 1)), None, today).is_err());
    }
}
