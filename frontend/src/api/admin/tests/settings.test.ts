import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { json, pair, resetAuthState, stubFetch } from "../../test-utils";
import { tokenStore } from "../../auth/tokens";
import { updateSettings, validateMpesaPatch, type MpesaAccount, type SettingsPatch } from "../settings";

beforeEach(() => {
  resetAuthState();
  tokenStore.set(pair(1));
});
afterEach(() => vi.unstubAllGlobals());

const body = (init: unknown) => JSON.parse((init as RequestInit).body as string);

describe("shop settings", () => {
  it("accepts only whole-shilling money and sensible ranges", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    const bad: SettingsPatch[] = [
      { min_order_cents: 50_050 }, { delivery_fee_cents: -100 }, { free_delivery_threshold_cents: 1.5 },
      { reservation_ttl_minutes: 0 }, { reservation_ttl_minutes: 31 }, { low_stock_threshold: -1 }, { shop_name: "  " },
    ];
    for (const patch of bad) await expect(updateSettings(patch)).rejects.toMatchObject({ code: "validation_failed" });
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("sends only what changed, and 0 switches the free-delivery waiver off", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    await updateSettings({ min_order_cents: 50_000, free_delivery_threshold_cents: 0, low_stock_threshold: 0 });
    expect(body(fetchMock.mock.calls[0][1])).toEqual({ min_order_cents: 50_000, free_delivery_threshold_cents: 0, low_stock_threshold: 0 });
  });
});

describe("M-Pesa account", () => {
  const paybill: MpesaAccount = { kind: "paybill", shortcode: "174379", till_number: null };
  const till: MpesaAccount = { kind: "till", shortcode: "174379", till_number: "5551234" };

  it("validates the combined result, like the server", () => {
    expect(() => validateMpesaPatch(paybill, { kind: "till" })).toThrow(); // a till needs a number
    expect(() => validateMpesaPatch(paybill, { shortcode: "12ab" })).toThrow();
    expect(() => validateMpesaPatch({ kind: "paybill", shortcode: null, till_number: null }, {})).toThrow();
    expect(validateMpesaPatch(paybill, { kind: "till", till_number: "5551234" })).toEqual(till);
    expect(validateMpesaPatch(till, { kind: "paybill" })).toEqual({ kind: "paybill", shortcode: "174379" });
  });
});