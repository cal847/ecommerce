import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { addItem, checkoutBlocker, getCart, lineProblem, mergeGuestCart, setQuantity, type CartLine, type CartView } from "./cart";
import { cartToken } from "./cartToken";
import type { ShopSettings } from "../settings";
import { bearer, json, pair, resetAuthState, stubFetch } from "../test-utils";
import { tokenStore } from "../auth/tokens";

beforeEach(resetAuthState);
afterEach(() => vi.unstubAllGlobals());

const T = "0b9c6f5e-3a1d-4c8e-9f2a-7d4e1b6a5c30";
const V = "7e2d1c9a-5b3f-4a6e-8d10-2c4f6a8b0e12";
const view = (over: Partial<CartView> = {}): CartView => ({
  cart_token: null, items: [], item_count: 0, subtotal_cents: 0, has_issues: false, ...over,
});
const header = (init: unknown, name: string) => ((init as RequestInit).headers as Record<string, string>)[name];

describe("guest token", () => {
  it("stores the token from the first add and sends it afterwards", async () => {
    const fetchMock = stubFetch(() => json(200, view({ cart_token: T, item_count: 2 })));
    await addItem(V, 2);
    expect(header(fetchMock.mock.calls[0][1], "X-Cart-Token")).toBeUndefined();
    expect(cartToken.get()).toBe(T);

    await getCart();
    expect(header(fetchMock.mock.calls[1][1], "X-Cart-Token")).toBe(T);
  });

  it("keeps the stored token when a response carries none", async () => {
    cartToken.set(T);
    stubFetch(() => json(200, view()));
    await getCart();
    expect(cartToken.get()).toBe(T);
  });

  it("ignores a corrupted stored token instead of sending it", async () => {
    localStorage.setItem("shop.cart_token", "garbage");
    const fetchMock = stubFetch(() => json(200, view()));
    await getCart();
    expect(header(fetchMock.mock.calls[0][1], "X-Cart-Token")).toBeUndefined();
  });
});

describe("merge", () => {
  it("sends both the login and the guest token, then forgets the guest token", async () => {
    tokenStore.set(pair(1));
    cartToken.set(T);
    const fetchMock = stubFetch(() => json(200, view({ item_count: 3 })));

    await mergeGuestCart();
    const [url, init] = fetchMock.mock.calls[0];
    expect(String(url)).toMatch(/\/cart\/merge$/);
    expect((init as RequestInit).method).toBe("POST");
    expect(bearer(init as RequestInit)).toBe("Bearer access-1");
    expect(header(init, "X-Cart-Token")).toBe(T);
    expect(cartToken.get()).toBeNull();
  });

  it("keeps the guest token when the merge fails, so it can be retried", async () => {
    tokenStore.set(pair(1));
    cartToken.set(T);
    stubFetch(() => json(500, { error: { code: "internal_error", message: "x" } }));
    await expect(mergeGuestCart()).rejects.toMatchObject({ status: 500 });
    expect(cartToken.get()).toBe(T);
  });

  it("just loads the cart when there is no guest cart to merge", async () => {
    tokenStore.set(pair(1));
    const fetchMock = stubFetch(() => json(200, view()));
    await mergeGuestCart();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(String(fetchMock.mock.calls[0][0])).toMatch(/\/cart$/);
  });
});

describe("quantities", () => {
  it("removes the line when the quantity is set to zero", async () => {
    const fetchMock = stubFetch(() => json(200, view()));
    await setQuantity(V, 0);
    const [url, init] = fetchMock.mock.calls[0];
    expect((init as RequestInit).method).toBe("DELETE");
    expect(String(url)).toContain(`/cart/items/${V}`);
  });

  it("rejects bad quantities before calling the server", async () => {
    const fetchMock = stubFetch(() => json(200, view()));
    for (const q of [0, -1, 21, 1.5]) {
      await expect(addItem(V, q)).rejects.toMatchObject({ code: "validation_failed" });
    }
    expect(fetchMock).not.toHaveBeenCalled();
  });
});

describe("checkout helpers", () => {
  const line = (over: Partial<CartLine> = {}): CartLine => ({
    variant_id: V, product_id: "p", product_name: "Soda", product_slug: "soda", variant_name: "500ml", sku: "S1",
    unit_price_cents: 6000, quantity: 2, line_total_cents: 12000, available: 10, purchasable: true, image_url: null, ...over,
  });
  const settings: ShopSettings = {
    shop_name: "Shop", reservation_ttl_minutes: 3, min_order_cents: 10_000, delivery_fee_cents: 0, free_delivery_threshold_cents: null,
  };

  it("flags unavailable and over-stock lines", () => {
    expect(lineProblem(line())).toBeNull();
    expect(lineProblem(line({ purchasable: false }))).toBe("unavailable");
    expect(lineProblem(line({ quantity: 5, available: 3 }))).toBe("not_enough_stock");
  });

  it("explains why checkout is blocked", () => {
    expect(checkoutBlocker(view(), settings)).toMatch(/empty/);
    expect(checkoutBlocker(view({ items: [line({ purchasable: false })], subtotal_cents: 0 }), settings)).toMatch(/attention/);
    expect(checkoutBlocker(view({ items: [line()], subtotal_cents: 5_000 }), settings)).toMatch("The minimum order is Ksh 100.");
    expect(checkoutBlocker(view({ items: [line()], subtotal_cents: 12_000 }), settings)).toBeNull();
  });
});