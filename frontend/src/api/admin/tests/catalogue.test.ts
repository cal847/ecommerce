import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { bearer, json, pair, resetAuthState, stubFetch } from "../../test-utils";
import { tokenStore } from "../../auth/tokens";
import {
  adjustStock, createProduct, deactivateProduct, listAdminProducts, updateProduct, updateVariant,
  type CreateProductInput, type StockAdjustment,
} from "../catalogue";

beforeEach(() => {
  resetAuthState();
  tokenStore.set(pair(1));
});
afterEach(() => vi.unstubAllGlobals());

const body = (init: unknown) => JSON.parse((init as RequestInit).body as string);
const variant = { sku: "COLA-500", name: "500ml", price_cents: 6000, stock_on_hand: 20 };

describe("products", () => {
  it("sends a cleaned body with the login token", async () => {
    const fetchMock = stubFetch(() => json(201, {}));
    await createProduct({ name: "  Cola ", variants: [{ ...variant, sku: " COLA-500 " }], image_urls: [" https://cdn.example.com/a.jpg "] });

    const [url, init] = fetchMock.mock.calls[0];
    expect(String(url)).toMatch(/\/admin\/products$/);
    expect(bearer(init as RequestInit)).toBe("Bearer access-1");
    expect(body(init)).toEqual({ name: "Cola", variants: [variant], image_urls: ["https://cdn.example.com/a.jpg"] });
  });

  it("rejects bad products before calling the server", async () => {
    const fetchMock = stubFetch(() => json(201, {}));
    const base: CreateProductInput = { name: "Cola", variants: [variant] };
    const bad: CreateProductInput[] = [
      { ...base, name: " " },
      { ...base, variants: [] },
      { ...base, variants: [{ ...variant, price_cents: 6050 }] }, // KES 60.50
      { ...base, variants: [{ ...variant, price_cents: 0 }] },
      { ...base, variants: [{ ...variant, sku: "bad sku!" }] },
      { ...base, variants: [variant, { ...variant, name: "1l" }] }, // same SKU twice
      { ...base, variants: [variant, { ...variant, sku: "COLA-1L" }] }, // same name twice
      { ...base, image_urls: ["http://insecure.example.com/a.jpg"] },
      { ...base, image_urls: Array<string>(11).fill("https://cdn.example.com/a.jpg") },
    ];
    for (const input of bad) await expect(createProduct(input)).rejects.toMatchObject({ code: "validation_failed" });
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("updates only the fields that are set, and an empty description clears it", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    await updateProduct("p1", { is_active: false });
    await updateProduct("p1", { description: "" });
    expect(body(fetchMock.mock.calls[0][1])).toEqual({ is_active: false });
    expect(body(fetchMock.mock.calls[1][1])).toEqual({ description: "" });
  });

  it("copes with the empty 204 answer of a deactivate", async () => {
    const fetchMock = stubFetch(() => new Response(null, { status: 204 }));
    await expect(deactivateProduct("p1")).resolves.toBeUndefined();
    expect((fetchMock.mock.calls[0][1] as RequestInit).method).toBe("DELETE");
  });

  it("checks variant prices on update", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    await expect(updateVariant("v1", { price_cents: 6050 })).rejects.toMatchObject({ code: "validation_failed" });
    expect(fetchMock).not.toHaveBeenCalled();
    await updateVariant("v1", { price_cents: 7000 });
    expect(body(fetchMock.mock.calls[0][1])).toEqual({ price_cents: 7000 });
  });
});

describe("stock", () => {
  it("sends a valid adjustment and returns the new level", async () => {
    const fetchMock = stubFetch(() => json(200, { variant_id: "v1", stock_on_hand: 30 }));
    await expect(adjustStock("v1", { delta: 10, reason: "restock", note: " Supplier delivery " })).resolves.toEqual({
      variant_id: "v1", stock_on_hand: 30,
    });
    expect(String(fetchMock.mock.calls[0][0])).toMatch(/\/admin\/variants\/v1\/stock$/);
    expect(body(fetchMock.mock.calls[0][1])).toEqual({ delta: 10, reason: "restock", note: "Supplier delivery" });
  });

  it("refuses changes the server would refuse", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    const bad: StockAdjustment[] = [
      { delta: 5, reason: "restock", note: "  " }, // a note is mandatory
      { delta: 0, reason: "adjustment", note: "x" },
      { delta: 1.5, reason: "adjustment", note: "x" },
      { delta: -3, reason: "restock", note: "x" }, // restock must add
      { delta: 3, reason: "return", note: "x" }.delta === 3 ? { delta: -3, reason: "return", note: "x" } : { delta: 0, reason: "return", note: "x" },
      { delta: 3, reason: "damage", note: "x" }, // damage must remove
      { delta: 2_000_000, reason: "restock", note: "x" },
    ];
    for (const a of bad) await expect(adjustStock("v1", a)).rejects.toMatchObject({ code: "validation_failed" });
    expect(fetchMock).not.toHaveBeenCalled();

    await adjustStock("v1", { delta: -2, reason: "adjustment", note: "stock count" }); // a correction may go either way
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});

describe("permissions", () => {
  it("surfaces a 403 without trying to refresh the session", async () => {
    const fetchMock = stubFetch(() => json(403, { error: { code: "forbidden", message: "you do not have permission to do that" } }));
    await expect(listAdminProducts()).rejects.toMatchObject({ status: 403, code: "forbidden" });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});