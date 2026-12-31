import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { json, pair, resetAuthState, stubFetch } from "../../test-utils";
import { tokenStore } from "../../auth/tokens";
import { listAdminOrders, startProcessing } from "../orders";
import { describeReview, listAdminPayments, resolvePayment, REVIEW_GUIDANCE } from "../payments";

beforeEach(() => {
  resetAuthState();
  tokenStore.set(pair(1));
});
afterEach(() => vi.unstubAllGlobals());

const page = { items: [], page: 1, per_page: 20, total: 0 };
const query = (fetchMock: ReturnType<typeof stubFetch>, i = 0) =>
  Object.fromEntries(new URL(String(fetchMock.mock.calls[i][0])).searchParams);

describe("orders", () => {
  it("filters, trims the search and drops empty values", async () => {
    const fetchMock = stubFetch(() => json(200, page));
    await listAdminOrders({ status: "paid", q: "  1042 ", page: 2 });
    await listAdminOrders({ q: "   " });
    expect(query(fetchMock, 0)).toEqual({ status: "paid", q: "1042", page: "2" });
    expect(query(fetchMock, 1)).toEqual({});
  });

  it("starts processing with a body-less POST to the order's id", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    await startProcessing("o1");
    const [url, init] = fetchMock.mock.calls[0];
    expect(String(url)).toMatch(/\/admin\/orders\/o1\/start-processing$/);
    expect((init as RequestInit).method).toBe("POST");
    expect((init as RequestInit).body).toBeUndefined();
  });
});

describe("payments", () => {
  it("asks for the review queue", async () => {
    const fetchMock = stubFetch(() => json(200, page));
    await listAdminPayments({ problem: true });
    expect(query(fetchMock)).toEqual({ problem: "true" });
  });

  it("always sends a JSON body when resolving, with the note trimmed", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    await resolvePayment("pay1");
    await resolvePayment("pay1", "  Refunded via M-Pesa  ");
    const bodies = fetchMock.mock.calls.map(([, init]) => JSON.parse((init as RequestInit).body as string));
    expect(bodies).toEqual([{}, { note: "Refunded via M-Pesa" }]);
    expect(((fetchMock.mock.calls[0][1] as RequestInit).headers as Record<string, string>)["Content-Type"]).toBe("application/json");
  });

  it("explains every review reason, and has a fallback for unknown ones", () => {
    expect(Object.keys(REVIEW_GUIDANCE).sort()).toEqual(["amount_mismatch", "late_after_failure", "no_result", "order_not_payable"]);
    expect(describeReview("amount_mismatch").title).toMatch(/amount/i);
    expect(describeReview("something_new").title).toBe("Needs review");
    expect(describeReview(null).title).toBe("Needs review");
  });
});