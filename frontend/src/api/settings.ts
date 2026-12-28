import { api } from "./auth/client";
import type { Cents } from "./types";

/** Public shop rules. The backend enforces all of them again at checkout. */
export interface ShopSettings {
  shop_name: string;
  reservation_ttl_minutes: number; // how long a placed order holds stock while the customer pays
  min_order_cents: Cents;
  delivery_fee_cents: Cents;
  free_delivery_threshold_cents: Cents | null; // null = delivery is never waived
}

export const getSettings = (signal?: AbortSignal) => api.get<ShopSettings>("/settings", { auth: false, signal });

// ---------- display helpers: the server decides, these only let the UI warn early ----------

export function deliveryFeeFor(subtotalCents: Cents, s: ShopSettings): Cents {
  const t = s.free_delivery_threshold_cents;
  return t !== null && subtotalCents >= t ? 0 : s.delivery_fee_cents;
}

export const meetsMinimum = (subtotalCents: Cents, s: ShopSettings) => subtotalCents >= s.min_order_cents;

/** How much more to add, for a message like "Add KES 120 more to order". 0 when the minimum is met. */
export const shortfallCents = (subtotalCents: Cents, s: ShopSettings) => Math.max(0, s.min_order_cents - subtotalCents);

/** How much more for free delivery, or null when there is no waiver or it already applies. */
export function toFreeDeliveryCents(subtotalCents: Cents, s: ShopSettings): Cents | null {
  const t = s.free_delivery_threshold_cents;
  return t !== null && subtotalCents < t && s.delivery_fee_cents > 0 ? t - subtotalCents : null;
}