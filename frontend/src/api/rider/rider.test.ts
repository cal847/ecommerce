import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { listMyDeliveries, nextActions, reportDelivery } from "./rider";
import { json, pair, resetAuthState, stubFetch } from "../test-utils";
import { tokenStore } from "../auth/tokens";

beforeEach(() => {
  resetAuthState();
  tokenStore.set(pair(1));
});
afterEach(() => vi.unstubAllGlobals());

const body = (init: unknown) => JSON.parse((init as RequestInit).body as string);

describe("rider reports", () => {
  it("sends picked_up and delivered without a note, and trims one when given", async () => {
    const fetchMock = stubFetch(() => json(200, { id: "d1", status: "picked_up", order_status: "out_for_delivery" }));
    await reportDelivery("d1", "picked_up");
    await reportDelivery("d1", "failed", "  customer not answering ");
    expect(String(fetchMock.mock.calls[0][0])).toMatch(/\/rider\/deliveries\/d1\/status$/);
    expect((fetchMock.mock.calls[0][1] as RequestInit).method).toBe("PATCH");
    expect(body(fetchMock.mock.calls[0][1])).toEqual({ status: "picked_up" });
    expect(body(fetchMock.mock.calls[1][1])).toEqual({ status: "failed", note: "customer not answering" });
  });

  it("refuses what the server would refuse", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    await expect(reportDelivery("d1", "failed")).rejects.toMatchObject({ code: "validation_failed" }); // no note
    await expect(reportDelivery("d1", "failed", "   ")).rejects.toMatchObject({ code: "validation_failed" });
    await expect(reportDelivery("d1", "assigned" as never)).rejects.toMatchObject({ code: "validation_failed" });
    await expect(reportDelivery("d1", "delivered", "x".repeat(501))).rejects.toMatchObject({ code: "validation_failed" });
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("leaves the default list to the server and passes the history filter through", async () => {
    const fetchMock = stubFetch(() => json(200, { items: [], page: 1, per_page: 20, total: 0 }));
    await listMyDeliveries();
    await listMyDeliveries({ status: "delivered" });
    expect(new URL(String(fetchMock.mock.calls[0][0])).search).toBe("");
    expect(new URL(String(fetchMock.mock.calls[1][0])).searchParams.get("status")).toBe("delivered");
  });

  it("offers the right buttons for each state", () => {
    expect(nextActions("assigned").map((a) => a.status)).toEqual(["picked_up"]);
    expect(nextActions("picked_up").map((a) => a.status)).toEqual(["delivered", "failed"]);
    expect(nextActions("picked_up").find((a) => a.status === "failed")!.needsNote).toBe(true);
    for (const s of ["unassigned", "delivered", "failed"] as const) expect(nextActions(s)).toEqual([]);
  });

  it("does not sign out a rider who is refused", async () => {
    const fetchMock = stubFetch(() => json(403, { error: { code: "forbidden", message: "you do not have permission to do that" } }));
    await expect(listMyDeliveries()).rejects.toMatchObject({ status: 403 });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});