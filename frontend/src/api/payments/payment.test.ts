import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { paymentOutcome, startPayment, waitForPayment, type PaymentStatusView } from "./payments";
import { json, resetAuthState, stubFetch } from "../test-utils";

beforeEach(resetAuthState);
afterEach(() => vi.unstubAllGlobals());

const TOKEN = "11111111-2222-4333-8444-555555555555";
const ref = { token: TOKEN, phone: "0712345678" };
const view = (over: Partial<PaymentStatusView> = {}): PaymentStatusView => ({
  order_status: "pending_payment", payment_status: "pending", amount_cents: 12_000, mpesa_receipt: null,
  message: null, can_retry: false, attempts_left: 2, payment_expires_at: null, ...over,
});
const paid = () => view({ order_status: "paid", payment_status: "succeeded", mpesa_receipt: "NLJ7RT61SV" });
const body = (init: unknown) => JSON.parse((init as RequestInit).body as string);
const fast = { intervalMs: 1, rateLimitMs: 1 };

describe("startPayment", () => {
//   it("normalises the number to pay from, and rejects a bad one without calling the server", async () => {
//     const fetchMock = stubFetch(() => json(200, view()));
//     await expect(startPayment(ref, "12345")).rejects.toMatchObject({ code: "validation_failed" });
//     expect(fetchMock).not.toHaveBeenCalled();

//     await startPayment(ref, "0722 000 000");
//     expect(body(fetchMock.mock.calls[0][1])).toEqual({ phone: "254712345678", pay_with: "254722000000" });
//     expect(String(fetchMock.mock.calls[0][0])).toMatch(new RegExp(`/orders/${TOKEN}/pay$`));
//   });

  it("omits pay_with when not given", async () => {
    const fetchMock = stubFetch(() => json(200, view()));
    await startPayment(ref);
    expect(body(fetchMock.mock.calls[0][1])).toEqual({ phone: "0712345678" });
  });
});

describe("outcomes", () => {
  it("classifies every state", () => {
    expect(paymentOutcome(view({ payment_status: null }))).toBe("idle");
    expect(paymentOutcome(view())).toBe("waiting");
    expect(paymentOutcome(paid())).toBe("paid");
    expect(paymentOutcome(view({ order_status: "processing", payment_status: "succeeded" }))).toBe("paid");
    expect(paymentOutcome(view({ payment_status: "cancelled", can_retry: true }))).toBe("failed");
    expect(paymentOutcome(view({ payment_status: "timed_out" }))).toBe("failed");
    expect(paymentOutcome(view({ order_status: "cancelled", payment_status: "succeeded" }))).toBe("order_closed");
  });
});

describe("waitForPayment", () => {
  it("keeps polling until the payment settles and reports each update", async () => {
    let n = 0;
    stubFetch(() => json(200, ++n < 3 ? view() : paid()));
    const seen: string[] = [];
    const final = await waitForPayment(ref, { ...fast, onUpdate: (v) => seen.push(String(v.payment_status)) });
    expect(final.mpesa_receipt).toBe("NLJ7RT61SV");
    expect(seen).toEqual(["pending", "pending", "succeeded"]);
  });

  it("stops on a failed attempt so the screen can offer a retry", async () => {
    stubFetch(() => json(200, view({ payment_status: "cancelled", can_retry: true })));
    await expect(waitForPayment(ref, fast)).resolves.toMatchObject({ payment_status: "cancelled", can_retry: true });
  });

  it("rides out a rate limit, including the limiter's plain-text 429", async () => {
    let n = 0;
    stubFetch(() => (++n === 1 ? new Response("Too Many Requests", { status: 429 }) : json(200, paid())));
    await expect(waitForPayment(ref, fast)).resolves.toMatchObject({ order_status: "paid" });
  });

  it("rides out a short network drop but gives up on a long one", async () => {
    let n = 0;
    stubFetch(() => {
      if (++n === 1) throw new TypeError("offline");
      return json(200, paid());
    });
    await expect(waitForPayment(ref, fast)).resolves.toMatchObject({ order_status: "paid" });

    stubFetch(() => {
      throw new TypeError("offline");
    });
    await expect(waitForPayment(ref, fast)).rejects.toMatchObject({ code: "network_error" });
  });

  it("fails straight away on a real error such as a wrong phone", async () => {
    const fetchMock = stubFetch(() => json(404, { error: { code: "not_found", message: "order not found" } }));
    await expect(waitForPayment(ref, fast)).rejects.toMatchObject({ status: 404 });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("stops when the screen goes away", async () => {
    stubFetch(() => json(200, view()));
    const controller = new AbortController();
    setTimeout(() => controller.abort(), 15);
    await expect(waitForPayment(ref, { signal: controller.signal, intervalMs: 50 })).rejects.toMatchObject({ name: "AbortError" });
  });

  it("gives up after the maximum wait", async () => {
    stubFetch(() => json(200, view()));
    await expect(waitForPayment(ref, { intervalMs: 5, maxWaitMs: 20 })).rejects.toMatchObject({ code: "timeout" });
  });
});