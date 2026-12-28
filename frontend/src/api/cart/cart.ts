import { formatKsh } from "../../lib/money";
import { cartToken } from "./cartToken";
import { MAX_QTY_PER_LINE } from "../catalogue/catalogue";
import { api } from "../auth/client";
import { ApiError } from "../errors";
import { meetsMinimum, type ShopSettings } from "../settings";
import type { Cents, Uuid } from "../types";

export const MAX_CART_LINES = 50;

export interface CartLine {
  variant_id: Uuid;
  product_id: Uuid;
  product_name: string;
  product_slug: string;
  variant_name: string;
  sku: string;
  unit_price_cents: Cents;
  quantity: number;
  line_total_cents: Cents;
  available: number; 
  purchasable: boolean;
  image_url: string | null;
}

export interface CartView {
  cart_token: Uuid | null;
  items: CartLine[];
  item_count: number; 
  subtotal_cents: Cents;
  has_issues: boolean; // something is unavailable or exceeds stock
}

// ---------- plumbing ----------

/** Sent always: harmless for signed-in users, and needed if their session lapses mid-request. */
function guestHeaders(): Record<string, string> | undefined {
  const t = cartToken.get();
  return t ? { "X-Cart-Token": t } : undefined;
}

/** A guest's first add returns a token: keep it. Signed-in carts return null, which changes nothing. */
function remember(cart: CartView): CartView {
  if (cart.cart_token) cartToken.set(cart.cart_token);
  return cart;
}

function assertQuantity(q: number): void {
  if (!Number.isInteger(q) || q < 1 || q > MAX_QTY_PER_LINE) {
    throw new ApiError(422, "validation_failed", `Quantity must be between 1 and ${MAX_QTY_PER_LINE}.`);
  }
}

// ---------- calls (each returns the updated cart) ----------

export const getCart = async (signal?: AbortSignal) =>
  remember(await api.get<CartView>("/cart", { headers: guestHeaders(), signal }));

/** ADDS `quantity` to what is already in the cart. */
export async function addItem(variantId: Uuid, quantity = 1): Promise<CartView> {
  assertQuantity(quantity);
  return remember(
    await api.post<CartView>("/cart/items", { variant_id: variantId, quantity }, { headers: guestHeaders() }),
  );
}

/** SETS the quantity. Zero or less removes the line. */
export async function setQuantity(variantId: Uuid, quantity: number): Promise<CartView> {
  if (quantity <= 0) return removeItem(variantId);
  assertQuantity(quantity);
  return remember(
    await api.patch<CartView>(`/cart/items/${variantId}`, { quantity }, { headers: guestHeaders() }),
  );
}

/** Removing a line that isn't there is not an error. */
export const removeItem = async (variantId: Uuid) =>
  remember(await api.delete<CartView>(`/cart/items/${variantId}`, { headers: guestHeaders() }));

/**
 * Call right after a successful login, register or Google sign-in. Safe to call twice.
 * The guest token is deleted only after the merge succeeds, so a failure can be retried.
 */
export async function mergeGuestCart(): Promise<CartView> {
  const guest = cartToken.get();
  if (!guest) return getCart();
  const cart = await api.post<CartView>("/cart/merge", undefined, { headers: { "X-Cart-Token": guest } });
  cartToken.clear();
  return cart;
}

// ---------- helpers (pure) ----------

export type LineProblem = "unavailable" | "not_enough_stock";

export function lineProblem(l: CartLine): LineProblem | null {
  if (!l.purchasable) return "unavailable";
  if (l.quantity > l.available) return "not_enough_stock";
  return null;
}

/** Why the checkout button should be disabled, as a message for the customer, or null when it can proceed. */
export function checkoutBlocker(cart: CartView, settings: ShopSettings): string | null {
  if (cart.items.length === 0) return "Your cart is empty.";
  if (cart.items.some((l) => lineProblem(l) !== null)) return "Some items need attention before you can check out.";
  if (!meetsMinimum(cart.subtotal_cents, settings)) {
    return `The minimum order is ${formatKsh(settings.min_order_cents)}.`;
  }
  return null;
}