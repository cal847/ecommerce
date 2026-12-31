import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { json, pair, resetAuthState, stubFetch } from "../../test-utils";
import { tokenStore } from "../../auth/tokens";
import { assignRider, canAssign, listDeliveries, needsDispatch, ridersByAvailability, type RiderSummary } from "../../admin/deliveries";
import { canDeliver, isSelf, listUsers, setUserActive, setUserRole } from "../../admin/users";

beforeEach(() => {
  resetAuthState();
  tokenStore.set(pair(1));
});
afterEach(() => vi.unstubAllGlobals());

const body = (init: unknown) => JSON.parse((init as RequestInit).body as string);
const query = (fetchMock: ReturnType<typeof stubFetch>, i = 0) => Object.fromEntries(new URL(String(fetchMock.mock.calls[i][0])).searchParams);
const page = { items: [], page: 1, per_page: 20, total: 0 };

describe("users", () => {
  it("trims and caps the search, and drops an empty one", async () => {
    const fetchMock = stubFetch(() => json(200, page));
    await listUsers({ q: "  0712  ", page: 2 });
    await listUsers({ q: "   " });
    await listUsers({ q: "x".repeat(300) });
    expect(query(fetchMock, 0)).toEqual({ q: "0712", page: "2" });
    expect(query(fetchMock, 1)).toEqual({});
    expect(query(fetchMock, 2).q).toHaveLength(100);
  });

  it("sends role and active changes to the right place, and rejects an unknown role locally", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    await setUserRole("u1", "rider");
    await setUserActive("u1", false);
    expect(String(fetchMock.mock.calls[0][0])).toMatch(/\/admin\/users\/u1\/role$/);
    expect(body(fetchMock.mock.calls[0][1])).toEqual({ role: "rider" });
    expect(body(fetchMock.mock.calls[1][1])).toEqual({ is_active: false });

    await expect(setUserRole("u1", "superuser" as never)).rejects.toMatchObject({ code: "validation_failed" });
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("surfaces the server's guards as readable errors", async () => {
    stubFetch(() => json(409, { error: { code: "conflict", message: "this rider has active deliveries; reassign them first" } }));
    await expect(setUserRole("u1", "customer")).rejects.toMatchObject({ status: 409, message: /reassign/ });
  });

  it("knows who can take deliveries and who you are", () => {
    expect(canDeliver({ role: "rider", is_active: true })).toBe(true);
    expect(canDeliver({ role: "rider", is_active: false })).toBe(false);
    expect(canDeliver({ role: "customer", is_active: true })).toBe(false);
    expect(isSelf({ id: "u1" }, { id: "u1" })).toBe(true);
    expect(isSelf(null, { id: "u1" })).toBe(false);
  });
});

describe("deliveries", () => {
  it("asks for the queue with its filters", async () => {
    const fetchMock = stubFetch(() => json(200, page));
    await listDeliveries({ status: "unassigned", rider_id: "r1" });
    await listDeliveries();
    expect(query(fetchMock, 0)).toEqual({ status: "unassigned", rider_id: "r1" });
    expect(query(fetchMock, 1)).toEqual({});
  });

  it("assigns with the rider's id in the body", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    await assignRider("d1", "r1");
    expect(String(fetchMock.mock.calls[0][0])).toMatch(/\/admin\/deliveries\/d1\/assign$/);
    expect(body(fetchMock.mock.calls[0][1])).toEqual({ rider_id: "r1" });
  });

  it("mirrors the server's assignment rule and picks the least busy rider first", () => {
    for (const s of ["unassigned", "assigned", "failed"] as const) expect(canAssign({ status: s })).toBe(true);
    for (const s of ["picked_up", "delivered"] as const) expect(canAssign({ status: s })).toBe(false);
    expect(needsDispatch({ status: "failed" })).toBe(true);
    expect(needsDispatch({ status: "assigned" })).toBe(false);

    const rider = (id: string, name: string, active: number): RiderSummary => ({ id, full_name: name, phone: null, active_deliveries: active });
    expect(ridersByAvailability([rider("a", "Zed", 2), rider("b", "Amos", 0), rider("c", "Beth", 0)]).map((r) => r.id)).toEqual(["b", "c", "a"]);
  });
});