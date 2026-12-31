import { afterEach, describe, expect, it, vi } from "vitest";
import { buildCategoryTree, getProduct, listProducts, maxOrderable, type Category } from "./catalogue";
import { deliveryFeeFor, meetsMinimum, shortfallCents, toFreeDeliveryCents, type ShopSettings } from "../settings";
import { json, stubFetch } from "../test-utils";

afterEach(() => vi.unstubAllGlobals());

const urlOf = (fn: ReturnType<typeof stubFetch>) => new URL(String(fn.mock.calls[0][0]));

describe("catalogue requests", () => {
  it("sends only the filters that are set, and no token", async () => {
    const fetchMock = stubFetch(() => json(200, { items: [], page: 1, per_page: 20, total: 0 }));
    await listProducts({ q: "soda", category: "drinks", in_stock: true, min_price_cents: undefined, sort: "price_asc" });

    const url = urlOf(fetchMock);
    expect(url.pathname).toBe("/products");
    expect(Object.fromEntries(url.searchParams)).toEqual({ q: "soda", category: "drinks", in_stock: "true", sort: "price_asc" });
    expect((fetchMock.mock.calls[0][1] as RequestInit).headers).not.toHaveProperty("Authorization");
  });

  it("encodes slugs so odd characters cannot change the path", async () => {
    const fetchMock = stubFetch(() => json(404, { error: { code: "not_found", message: "product not found" } }));
    await expect(getProduct("a/b?c")).rejects.toMatchObject({ code: "not_found" });
    expect(String(fetchMock.mock.calls[0][0])).toContain("/products/a%2Fb%3Fc");
  });
});

describe("helpers", () => {
  const cat = (id: string, parent: string | null): Category => ({ id, parent_id: parent, name: id, slug: id });

  it("builds a category tree and keeps orphans visible", () => {
    const tree = buildCategoryTree([cat("drinks", null), cat("soda", "drinks"), cat("lost", "deleted-parent")]);
    expect(tree.map((n) => n.id).sort()).toEqual(["drinks", "lost"]);
    expect(tree.find((n) => n.id === "drinks")!.children.map((n) => n.id)).toEqual(["soda"]);
  });

  it("caps what can be ordered at availability and the 20-per-line limit", () => {
    expect(maxOrderable({ available: 3 })).toBe(3);
    expect(maxOrderable({ available: 500 })).toBe(20);
    expect(maxOrderable({ available: 0 })).toBe(0);
  });
});

describe("settings helpers", () => {
  const s = (over: Partial<ShopSettings>): ShopSettings => ({
    shop_name: "Shop", reservation_ttl_minutes: 3, min_order_cents: 50_000,
    delivery_fee_cents: 20_000, free_delivery_threshold_cents: 500_000, ...over,
  });

  it("applies the delivery fee and its waiver", () => {
    expect(deliveryFeeFor(499_900, s({}))).toBe(20_000);
    expect(deliveryFeeFor(500_000, s({}))).toBe(0);
    expect(deliveryFeeFor(1_000, s({ free_delivery_threshold_cents: null }))).toBe(20_000);
    expect(deliveryFeeFor(1_000, s({ delivery_fee_cents: 0 }))).toBe(0);
  });

  it("works out how far the customer is from the minimum and from free delivery", () => {
    expect(meetsMinimum(49_900, s({}))).toBe(false);
    expect(shortfallCents(30_000, s({}))).toBe(20_000);
    expect(shortfallCents(60_000, s({}))).toBe(0);
    expect(toFreeDeliveryCents(450_000, s({}))).toBe(50_000);
    expect(toFreeDeliveryCents(600_000, s({}))).toBeNull();
    expect(toFreeDeliveryCents(1_000, s({ free_delivery_threshold_cents: null }))).toBeNull();
  });
});