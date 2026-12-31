import { api } from "../auth/client";
import { ApiError } from "../errors";
import type { OrderStatus } from "../orders/orders";
import type { Cents, IsoDate, Page, Uuid } from "../types";

export type Granularity = "day" | "week" | "month" | "year";
export type TopGroup = "product" | "variant";
export type TopSort = "revenue" | "units";
export type DateString = string;

export const TIMEZONE = "Africa/Nairobi";

// ---------- shapes ----------

export interface PeriodTotals {
  orders: number;
  revenue_cents: Cents;
}

export interface ReviewSummary {
  count: number;
  amount_cents: Cents;
  oldest_at: IsoDate | null;
}

export interface Overview {
  today: PeriodTotals;
  this_month: PeriodTotals;
  pending_payment_orders: number;
  low_stock_count: number;
  low_stock_threshold: number;
  payments_needing_review: ReviewSummary;
}

export interface RevenuePoint {
  period: DateString; // first day of the day, week (a Monday), month or year
  orders: number;
  revenue_cents: Cents; // sales only, no felivery fee revenue
//   goods_cents: Cents;
  delivery_cents: Cents;
}

export interface RevenueReport {
  granularity: Granularity;
  from: DateString; // the effective range: rounded down to a bucket start, and `to` capped at today
  to: DateString;
  timezone: string;
  totals: {
    orders: number;
    revenue_cents: Cents;
    // goods_cents: Cents;
    delivery_cents: Cents;
    average_order_cents: Cents;
  };
  points: RevenuePoint[]; 
}

export interface TopProduct {
  product_id: Uuid | null;
  product_name: string;
  variant_name: string | null;
  sku: string | null; 
  units: number;
  revenue_cents: Cents; // goods only
}

export interface TopProductsReport {
  from: DateString;
  to: DateString;
  items: TopProduct[];
}

export interface StatusCount {
  status: OrderStatus;
  count: number;
}

export interface OrdersByStatus {
  from: DateString;
  to: DateString;
  total: number;
  statuses: StatusCount[]; 
}

export interface LowStockItem {
  product_id: Uuid;
  variant_id: Uuid;
  product_name: string;
  variant_name: string;
  sku: string;
  stock_on_hand: number;
  reserved: number; // held by orders that are being paid for
  available: number;
}

export interface LowStockReport extends Page<LowStockItem> {
  threshold: number;
}

// ---------- date helpers ----------

const MS_DAY = 86_400_000;
const DATE_RE = /^\d{4}-\d{2}-\d{2}$/;
const invalid = (message: string) => new ApiError(422, "validation_failed", message);

const parse = (d: DateString): Date => new Date(Date.UTC(Number(d.slice(0, 4)), Number(d.slice(5, 7)) - 1, Number(d.slice(8, 10))));
const fmt = (d: Date): DateString => d.toISOString().slice(0, 10);
const daysBetween = (from: DateString, to: DateString) => Math.round((parse(to).getTime() - parse(from).getTime()) / MS_DAY);

export function checkDate(d: DateString): DateString {
  if (!DATE_RE.test(d) || fmt(parse(d)) !== d) throw invalid("Dates must look like 2026-03-31.");
  return d;
}

/** Today's date in Nairobi, which can differ from the browser's date late in the evening elsewhere. */
export function nairobiToday(now: Date = new Date()): DateString {
  return new Intl.DateTimeFormat("en-CA", { timeZone: TIMEZONE, year: "numeric", month: "2-digit", day: "2-digit" }).format(now);
}

export const addDays = (d: DateString, n: number): DateString => fmt(new Date(parse(d).getTime() + n * MS_DAY));

/** Rounds down to the first day of the bucket. Weeks start on Monday. */
export function alignStart(g: Granularity, d: DateString): DateString {
  switch (g) {
    case "day": return d;
    case "week": return addDays(d, -((parse(d).getUTCDay() + 6) % 7));
    case "month": return `${d.slice(0, 8)}01`;
    case "year": return `${d.slice(0, 4)}-01-01`;
  }
}

export function bucketCount(g: Granularity, from: DateString, to: DateString): number {
  switch (g) {
    case "day": return daysBetween(from, to) + 1;
    case "week": return Math.floor(daysBetween(from, to) / 7) + 1;
    case "month": return (Number(to.slice(0, 4)) - Number(from.slice(0, 4))) * 12 + Number(to.slice(5, 7)) - Number(from.slice(5, 7)) + 1;
    case "year": return Number(to.slice(0, 4)) - Number(from.slice(0, 4)) + 1;
  }
}

export const MAX_BUCKETS: Record<Granularity, number> = { day: 366, week: 53, month: 13, year: 2 };
const DEFAULT_SPAN_DAYS: Record<Granularity, number> = { day: 29, week: 83, month: 364, year: 1460 };
export const MAX_RANGE_DAYS = 366;

/** What the server will use for a revenue request. Throws a readable 422 for ranges it would refuse. */
export function resolveSeries(g: Granularity, from: DateString | undefined, to: DateString | undefined, today: DateString = nairobiToday()) {
  const end = to ? checkDate(to) : today;
  const last = end < today ? end : today; // the future is clamped to today
  const start = from ? checkDate(from) : addDays(last, -DEFAULT_SPAN_DAYS[g]);
  if (start > last) throw invalid("The start date must not be after the end date, and the end date cannot be in the future.");
  const aligned = alignStart(g, start);
  const n = bucketCount(g, aligned, last);
  if (n > MAX_BUCKETS[g]) throw invalid(`That range has ${n} ${g}s. The maximum is ${MAX_BUCKETS[g]}.`);
  return { from: aligned, to: last };
}

/** A plain date range, defaulting to the last 30 days. */
export function resolveRange(from: DateString | undefined, to: DateString | undefined, today: DateString = nairobiToday()) {
  const end = to ? checkDate(to) : today;
  const last = end < today ? end : today;
  const start = from ? checkDate(from) : addDays(last, -29);
  if (start > last) throw invalid("The start date must not be after the end date, and the end date cannot be in the future.");
  if (daysBetween(start, last) + 1 > MAX_RANGE_DAYS) throw invalid(`The range can be at most ${MAX_RANGE_DAYS} days.`);
  return { from: start, to: last };
}

const SHORT_DAY = new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "short", timeZone: "UTC" });
const SHORT_MONTH = new Intl.DateTimeFormat("en-GB", { month: "short", year: "numeric", timeZone: "UTC" });

/** A short chart label for a revenue point: "11 Mar", "Wk 9 Mar", "Mar 2026" or "2026". */
export function periodLabel(period: DateString, g: Granularity): string {
  switch (g) {
    case "day": return SHORT_DAY.format(parse(period));
    case "week": return `Wk ${SHORT_DAY.format(parse(period))}`;
    case "month": return SHORT_MONTH.format(parse(period));
    case "year": return period.slice(0, 4);
  }
}

// ---------- calls ----------

export const getOverview = async (signal?: AbortSignal) => api.get<Overview>("/admin/analytics/overview", { signal });

export interface RevenueParams {
  granularity?: Granularity; // default: day
  from?: DateString;
  to?: DateString;
}

/** Counts an order on the day it was PAID, in Nairobi time. Cancelled and unpaid orders are excluded. */
export async function getRevenue(params: RevenueParams = {}, signal?: AbortSignal): Promise<RevenueReport> {
  resolveSeries(params.granularity ?? "day", params.from, params.to); // fail early with a clear message
  return api.get<RevenueReport>("/admin/analytics/revenue", { query: { ...params }, signal });
}

export interface TopProductsParams {
  from?: DateString;
  to?: DateString;
  by?: TopGroup; // default: product
  sort?: TopSort; // default: revenue
  limit?: number; // 1-50, default 10
}

export async function getTopProducts(params: TopProductsParams = {}, signal?: AbortSignal): Promise<TopProductsReport> {
  resolveRange(params.from, params.to);
  return api.get<TopProductsReport>("/admin/analytics/top-products", { query: { ...params }, signal });
}

/** Counts orders CREATED in the range, by the status they have now. */
export async function getOrdersByStatus(params: { from?: DateString; to?: DateString } = {}, signal?: AbortSignal): Promise<OrdersByStatus> {
  resolveRange(params.from, params.to);
  return api.get<OrdersByStatus>("/admin/analytics/orders-by-status", { query: { ...params }, signal });
}

export interface LowStockParams {
  threshold?: number;
  page?: number;
  per_page?: number;
}

export async function getLowStock(params: LowStockParams = {}, signal?: AbortSignal): Promise<LowStockReport> {
  const t = params.threshold;
  if (t !== undefined && (!Number.isInteger(t) || t < 0 || t > 100_000)) {
    throw invalid("The threshold must be a whole number between 0 and 100,000.");
  }
  return api.get<LowStockReport>("/admin/analytics/low-stock", { query: { ...params }, signal });
}