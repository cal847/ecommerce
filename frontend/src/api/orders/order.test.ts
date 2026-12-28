import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cartToken } from "../cart/cartToken";
import { guestOrders } from "./guestOrders";
import { cancelOrder, canPay, lookupOrder, placeOrder, refFor, type OrderView } from "./orders";
import { bearer, json, pair, resetAuthState, stubFetch } from "../test-utils";
import { tokenStore } from "../auth/tokens";

beforeEach(resetAuthState);
afterEach(() => vi.unstubAllGlobals());

const TOKEN = "11111111-2222-4333-8444-555555555555";
const CART = "0b9c6f5e-3a1d-4c8e-9f2a-7d4e1b6a5c30";
const order = (over: Partial<OrderView> = {}): OrderView => ({
  id: "o1", order_number: 1001, public_token: TOKEN, user_id: null, status: "pending_payment",
  customer_name: "Jane", customer_phone: "254712345678", delivery_address: "Moi Avenue, Nairobi", delivery_notes: null,
  subtotal_cents: 12_000, delivery_fee_cents: 0, total_cents: 12_000,
  created_at: "2026-12-28T10:00:00Z", updated_at: "2026-12-28T10:00:00Z",
  items: [], payment_expires_at: "2026-12-28T10:03:00Z", delivery: null, ...over,
});
const input = { customer_name: " Jane ", customer_phone: "0712 345 678", delivery_address: "Moi Avenue, Nairobi" };
const headers = (init: unknown) => (init as RequestInit).headers as Record<string, string>;
const body = (init: unknown) => JSON.parse((init as RequestInit).body as string);

describe("checkout", () => {
  it("sends the idempotency key and cart token, cleans the input, and remembers a guest order", async () => {
    cartToken.set(CART);
    const fetchMock = stubFetch(() => json(201, order()));
    await placeOrder(input);

    const [url, init] = fetchMock.mock.calls[0];
    expect(String(url)).toMatch(/\/checkout$/);
    expect(headers(init)["Idempotency-Key"]).toMatch(/^[\w-]{8,64}$/);
    expect(headers(init)["X-Cart-Token"]).toBe(CART);
    expect(body(init)).toEqual({ customer_name: "Jane", customer_phone: "0712 345 678", delivery_address: "Moi Avenue, Nairobi" });
    expect(guestOrders.list()).toMatchObject([{ token: TOKEN, phone: "254712345678", order_number: 1001 }]);
  });

  it("does not remember orders that belong to an account", async () => {
    tokenStore.set(pair(1));
    stubFetch(() => json(201, order({ user_id: "u1" })));
    await placeOrder(input);
    expect(guestOrders.list()).toEqual([]);
  });

  it("reuses the key for a retry and uses a new one after success", async () => {
    let n = 0;
    const fetchMock = stubFetch(() =>
      ++n === 1 ? json(409, { error: { code: "conflict", message: "only 1 of 'Soda 500ml' left" } }) : json(201, order()),
    );
    await expect(placeOrder(input)).rejects.toMatchObject({ code: "conflict", message: "only 1 of 'Soda 500ml' left" });
    await placeOrder(input); // retry of the same attempt
    await placeOrder(input); // a new attempt

    const keys = fetchMock.mock.calls.map(([, init]) => headers(init)["Idempotency-Key"]);
    expect(keys[0]).toBe(keys[1]);
    expect(keys[2]).not.toBe(keys[1]);
  });

//   it("rejects bad input before calling the server", async () => {
//     const fetchMock = stubFetch(() => json(201, order()));
//     await expect(placeOrder({ ...input, customer_phone: "12345" })).rejects.toMatchObject({ code: "validation_failed" });
//     await expect(placeOrder({ ...input, customer_name: "J" })).rejects.toMatchObject({ code: "validation_failed" });
//     await expect(placeOrder({ ...input, delivery_address: "x" })).rejects.toMatchObject({ code: "validation_failed" });
//     expect(fetchMock).not.toHaveBeenCalled();
//   });
});

describe("reaching an order", () => {
  it("lookup needs a valid token and phone, answers a miss without revealing which was wrong, and remembers the order", async () => {
    const fetchMock = stubFetch(() => json(200, order()));
    await expect(lookupOrder("not-a-token", "0712345678")).rejects.toMatchObject({ status: 404 });
    await expect(lookupOrder(TOKEN, "  ")).rejects.toMatchObject({ status: 404 });
    expect(fetchMock).not.toHaveBeenCalled();

    await lookupOrder(TOKEN, "0712 345 678");
    expect(body(fetchMock.mock.calls[0][1])).toEqual({ public_token: TOKEN, phone: "0712 345 678" });
    expect(guestOrders.list()).toHaveLength(1);
  });

  it("guest calls go out without the login token; an owner's call carries it", async () => {
    tokenStore.set(pair(1));
    const fetchMock = stubFetch(() => json(200, order({ status: "cancelled" })));

    await cancelOrder({ token: TOKEN, phone: "0712345678" });
    const [, guest] = fetchMock.mock.calls[0];
    expect(bearer(guest as RequestInit)).toBeUndefined();
    expect(body(guest)).toEqual({ phone: "0712345678" });

    await cancelOrder({ token: TOKEN });
    const [, owner] = fetchMock.mock.calls[1];
    expect(bearer(owner as RequestInit)).toBe("Bearer access-1");
    expect(body(owner)).toEqual({});
  });

  it("builds the right ref", () => {
    expect(refFor(order())).toEqual({ token: TOKEN, phone: "254712345678" });
    expect(refFor(order({ user_id: "u1" }))).toEqual({ token: TOKEN });
  });

  it("knows when paying can still work", () => {
    const now = Date.parse("2026-12-28T10:01:00Z");
    expect(canPay(order(), now)).toBe(true);
    expect(canPay(order(), Date.parse("2026-12-28T10:04:00Z"))).toBe(false);
    expect(canPay(order({ status: "paid" }), now)).toBe(false);
    expect(canPay(order({ payment_expires_at: null }), now)).toBe(false);
  });
});