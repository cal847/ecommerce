import { api } from "../auth/client";
import { ApiError } from "../errors";
import type { ShopSettings } from "../settings";
import type { Cents } from "../types";

export interface AdminSettings extends ShopSettings {
  low_stock_threshold: number;
}

export interface SettingsPatch {
  shop_name?: string;
  reservation_ttl_minutes?: number; 
  min_order_cents?: Cents;
  delivery_fee_cents?: Cents;
  free_delivery_threshold_cents?: Cents;
  low_stock_threshold?: number;
}

export type MpesaKind = "paybill" | "till";

export interface MpesaAccount {
  kind: MpesaKind;
  shortcode: string | null; // null until the shop has set one: payments are refused until then
  till_number: string | null; 
}

export interface MpesaPatch {
  kind?: MpesaKind;
  shortcode?: string;
  till_number?: string;
}

const invalid = (message: string) => new ApiError(422, "validation_failed", message);

const MONEY_FIELDS = [
  ["Minimum order", "min_order_cents"],
  ["Delivery fee", "delivery_fee_cents"],
  ["Free delivery threshold", "free_delivery_threshold_cents"],
] as const;

function integerIn(field: string, v: number, min: number, max: number): void {
  if (!Number.isInteger(v) || v < min || v > max) throw invalid(`${field} must be a whole number between ${min} and ${max}.`);
}

export function validateSettingsPatch(p: SettingsPatch): SettingsPatch {
  const out: SettingsPatch = {};
  if (p.shop_name !== undefined) {
    const name = p.shop_name.trim();
    if ([...name].length < 1 || [...name].length > 100) throw invalid("Shop name must be 1-100 characters.");
    out.shop_name = name;
  }
  if (p.reservation_ttl_minutes !== undefined) {
    integerIn("The payment window (minutes)", p.reservation_ttl_minutes, 1, 30);
    out.reservation_ttl_minutes = p.reservation_ttl_minutes;
  }
  for (const [label, key] of MONEY_FIELDS) {
    const v = p[key];
    if (v === undefined) continue;
    if (!Number.isInteger(v) || v < 0 || v > 100_000_000 || v % 100 !== 0) {
      throw invalid(`${label} must be a whole number of shillings.`);
    }
    out[key] = v;
  }
  if (p.low_stock_threshold !== undefined) {
    integerIn("The low-stock threshold", p.low_stock_threshold, 0, 100_000);
    out.low_stock_threshold = p.low_stock_threshold;
  }
  return out;
}

const digits = (field: string, v: string): string => {
  const t = v.trim();
  if (!/^\d{5,7}$/.test(t)) throw invalid(`${field} must be 5-7 digits.`);
  return t;
};

/** Validation: a till needs a till number, a paybill drops it. */
export function validateMpesaPatch(current: MpesaAccount, patch: MpesaPatch): MpesaPatch {
  const kind = patch.kind ?? current.kind;
  const shortcode = patch.shortcode ?? current.shortcode;
  if (!shortcode) throw invalid("Enter the shortcode.");
  const out: MpesaPatch = { kind, shortcode: digits("Shortcode", shortcode) };
  if (kind === "till") {
    const till = patch.till_number ?? current.till_number;
    if (!till) throw invalid("Enter the till number.");
    out.till_number = digits("Till number", till);
  }
  return out;
}

export const getAdminSettings = async (signal?: AbortSignal) => api.get<AdminSettings>("/admin/settings", { signal });

/** Changes are audited. Reservation changes apply to new orders only. */
export async function updateSettings(patch: SettingsPatch): Promise<AdminSettings> {
  return api.patch<AdminSettings>("/admin/settings", validateSettingsPatch(patch));
}

export const getMpesaAccount = async (signal?: AbortSignal) => api.get<MpesaAccount>("/admin/settings/mpesa", { signal });

export async function updateMpesaAccount(current: MpesaAccount, patch: MpesaPatch): Promise<MpesaAccount> {
  return api.patch<MpesaAccount>("/admin/settings/mpesa", validateMpesaPatch(current, patch));
}