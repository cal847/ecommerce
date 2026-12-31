import { cartToken } from "../cart/cartToken";
import { api } from "../auth/client";
import { ApiError } from "../errors";
import { guestOrders } from "./guestOrders";
import type { Cents, IsoDate, Page, Uuid } from "../types";

export type OrderStatus = "pending_payment" | "paid" | "processing" | "out_for_delivery" | "delivered" | "cancelled";
export type DeliveryStatus = "unassigned" | "assigned" | "picked_up" | "delivered" | "failed";

export interface Order {
  id: Uuid;
  order_number: number; 
  public_token: Uuid; // the guest's key to this order
  user_id: Uuid | null; // null = placed as a guest
  status: OrderStatus;
  customer_name: string;
  customer_phone: string;
  delivery_address: string;
  delivery_notes: string | null;
  subtotal_cents: Cents;
  delivery_fee_cents: Cents;
  total_cents: Cents;
  created_at: IsoDate;
  updated_at: IsoDate;
}

/** A snapshot: prices and names are frozen at checkout, even if the product changes later. */
export interface OrderItem {
  id: Uuid;
  order_id: Uuid;
  variant_id: Uuid | null;
  product_name: string;
  variant_name: string;
  sku: string;
  unit_price_cents: Cents;
  quantity: number;
}

export interface DeliveryTracking {
  status: DeliveryStatus;
  rider_first_name: string | null;
  rider_phone: string | null; // only while the parcel is with the rider
  assigned_at: IsoDate | null;
  delivered_at: IsoDate | null;
}

export interface OrderView extends Order {
  items: OrderItem[];
  payment_expires_at: IsoDate | null; 
  delivery: DeliveryTracking | null;
}

export interface CheckoutInput {
  customer_name: string;
  customer_phone: string; 
  delivery_address: string;
  delivery_notes?: string;
}

/** How to reach an order. A phone means guest access (sent without the login token). */
export interface OrderRef {
  token: Uuid;
  phone?: string;
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
export const isUuid = (s: string) => UUID.test(s);

const notFound = () => new ApiError(404, "not_found", "We couldn't find an order with those details.");
const invalid = (message: string) => new ApiError(422, "validation_failed", message);

/** The right ref for an order we hold: owners need only the token, guests need the phone too. */
export const refFor = (o: Pick<Order, "public_token" | "user_id" | "customer_phone">): OrderRef =>
  o.user_id ? { token: o.public_token } : { token: o.public_token, phone: o.customer_phone };

/** Body and auth mode for every call that targets one order. */
export function orderAccess(ref: OrderRef): { body: { phone?: string }; auth: boolean } {
  if (!ref.phone) return { body: {}, auth: true }
  else  return { body: { phone: ref.phone }, auth: false };
}

// ---------- the checkout attempt key ----------

const KEY_STORE = "shop.checkout_key"; // the idempotency key

/**
 * One key per checkout attempt.
 */
export function checkoutKey(): string {
  try {
    const existing = sessionStorage.getItem(KEY_STORE);
    if (existing) return existing;
    const fresh = crypto.randomUUID();
    sessionStorage.setItem(KEY_STORE, fresh);
    return fresh;
  } catch {
    return crypto.randomUUID();
  }
}

export function resetCheckoutKey(): void {
  try {
    sessionStorage.removeItem(KEY_STORE);
  } catch {
    /* nothing to do */
  }
}

// ---------- calls ----------

const chars = (s: string) => [...s.trim()].length;

/** Same rules as the server, so mistakes show up before a request is sent. Returns the cleaned body. */
export function validateCheckout(input: CheckoutInput): CheckoutInput {
  const name = input.customer_name.trim();
  const address = input.delivery_address.trim();
  const notes = input.delivery_notes?.trim();
  const phone = input.customer_phone;
  if (chars(name) < 2 || chars(name) > 100) throw invalid("Enter your name (2 to 100 characters).");
  if (!phone) throw invalid("Enter a valid Kenyan mobile number, for example 0712 345 678.");
  if (chars(address) < 5 || chars(address) > 300) throw invalid("Enter a delivery address (5 to 300 characters).");
  if (notes && chars(notes) > 300) throw invalid("Delivery notes can be at most 300 characters.");
  return { customer_name: name, customer_phone: phone, delivery_address: address, ...(notes ? { delivery_notes: notes } : {}) };
}

/**
 * Turns the current cart into an order. Guests are remembered on this device automatically.
 * Errors worth showing as they are: 409 ("only 2 of 'Soda 500ml' left") and 422 (below the minimum order).
 * On any error the cart is untouched, and the same key is reused on the next try.
 */
export async function placeOrder(input: CheckoutInput, key: string = checkoutKey()): Promise<OrderView> {
  const body = validateCheckout(input);
  const headers: Record<string, string> = { "Idempotency-Key": key };
  const guestCart = cartToken.get();
  if (guestCart) headers["X-Cart-Token"] = guestCart;

  const order = await api.post<OrderView>("/checkout", body, { headers });
  resetCheckoutKey();
  if (order.user_id === null) guestOrders.remember(order);
  return order;
}

/** "Find my order" for guests. */
export async function lookupOrder(token: string, phone: string): Promise<OrderView> {
  if (!isUuid(token.trim()) || !phone.trim() ) throw notFound();
  const order = await api.post<OrderView>(
    "/orders/lookup", { public_token: token.trim(), phone: phone.trim() }, { auth: false },
  );
  if (order.user_id === null) guestOrders.remember(order);
  return order;
}

/** Loads one order by whichever route fits the ref. */
export function loadOrder(ref: OrderRef): Promise<OrderView> {
  if (ref.phone) return lookupOrder(ref.token, ref.phone);
  if (!isUuid(ref.token)) return Promise.reject(notFound());
  return api.get<OrderView>(`/orders/${ref.token}`);
}

/** A signed-in user's orders, newest first. */
export const orderHistory = (page = 1, perPage = 20) =>
  api.get<Page<Order>>("/orders", { query: { page, per_page: perPage } });

/** Only works while the order is unpaid and no payment is in progress. */
export async function cancelOrder(ref: OrderRef): Promise<OrderView> {
  if (!isUuid(ref.token)) throw notFound();
  const { body, auth } = orderAccess(ref);
  return api.post<OrderView>(`/orders/${ref.token}/cancel`, body, { auth });
}

// ---------- helpers (pure) ----------

export const ORDER_STATUS_LABEL: Record<OrderStatus, string> = {
  pending_payment: "Awaiting payment",
  paid: "Paid",
  processing: "Being prepared",
  out_for_delivery: "Out for delivery",
  delivered: "Delivered",
  cancelled: "Cancelled",
};

export const DELIVERY_STATUS_LABEL: Record<DeliveryStatus, string> = {
  unassigned: "Waiting for a rider",
  assigned: "Rider assigned",
  picked_up: "On the way",
  delivered: "Delivered",
  failed: "Delivery failed",
};

export const canCancel = (o: Pick<Order, "status">) => o.status === "pending_payment";

/** True while the stock hold is still running, so paying can work. */
export function canPay(o: Pick<OrderView, "status" | "payment_expires_at">, now = Date.now()): boolean {
  return o.status === "pending_payment" && !!o.payment_expires_at && Date.parse(o.payment_expires_at) > now;
}

export function secondsLeft(iso: IsoDate | null, now = Date.now()): number {
  return iso ? Math.max(0, Math.ceil((Date.parse(iso) - now) / 1000)) : 0;
}