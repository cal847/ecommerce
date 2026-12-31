import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "./client";
import { tokenStore } from "./tokens";
import { bearer, isRefresh, json, pair, resetAuthState, stubFetch, unauthorized } from "../test-utils";

beforeEach(resetAuthState);
afterEach(() => vi.unstubAllGlobals());

describe("errors", () => {
  it("turns the backend's error JSON into an ApiError", async () => {
    stubFetch(() => json(409, { error: { code: "conflict", message: "your cart is empty" } }));
    await expect(api.post("/checkout", {})).rejects.toMatchObject({
      status: 409, code: "conflict", message: "your cart is empty",
    });
  });

  it("copes with the rate limiter's plain-text 429", async () => {
    stubFetch(() => new Response("Too Many Requests! Wait for 3s", { status: 429 }));
    await expect(api.get("/products")).rejects.toMatchObject({ status: 429, code: "rate_limited" });
  });

  it("reports an unreachable server as network_error", async () => {
    stubFetch(() => {
      throw new TypeError("Failed to fetch");
    });
    await expect(api.get("/products")).rejects.toMatchObject({ status: 0, code: "network_error" });
  });
});

describe("session handling", () => {
  it("refreshes once on a 401 and retries with the new token", async () => {
    tokenStore.set(pair(1));
    const fetchMock = stubFetch((url, init) => {
      if (isRefresh(url)) return json(200, pair(2));
      return bearer(init) === "Bearer access-2" ? json(200, { ok: true }) : unauthorized();
    });

    await expect(api.get("/orders")).resolves.toEqual({ ok: true });
    expect(fetchMock.mock.calls.filter(([u]) => isRefresh(String(u)))).toHaveLength(1);
    expect(tokenStore.getRefresh()).toBe("refresh-2");
  });

  it("shares ONE refresh between simultaneous requests", async () => {
    tokenStore.set(pair(1));
    let refreshes = 0;
    stubFetch(async (url, init) => {
      if (isRefresh(url)) {
        refreshes++;
        await new Promise((r) => setTimeout(r, 20));
        return json(200, pair(2));
      }
      return bearer(init) === "Bearer access-2" ? json(200, { ok: true }) : unauthorized();
    });

    await Promise.all([api.get("/a"), api.get("/b"), api.get("/c")]);
    expect(refreshes).toBe(1); // a second call would reuse a rotated token and sign everyone out
  });

  it("signs out locally when the refresh token is rejected", async () => {
    tokenStore.set(pair(1));
    stubFetch(() => unauthorized());
    await expect(api.get("/orders")).rejects.toMatchObject({ status: 401 });
    expect(tokenStore.getRefresh()).toBeNull();
  });

  it("keeps the session when the refresh fails for a temporary reason", async () => {
    tokenStore.set(pair(1));
    stubFetch((url) => (isRefresh(url) ? json(503, { error: { code: "internal_error", message: "x" } }) : unauthorized()));
    await expect(api.get("/orders")).rejects.toMatchObject({ status: 503 });
    expect(tokenStore.getRefresh()).toBe("refresh-1");
  });

  it("never treats a returning user as a guest after a reload", async () => {
    localStorage.setItem("shop.refresh_token", "refresh-1"); // a reload: no access token in memory
    const fetchMock = stubFetch((url) => (isRefresh(url) ? json(200, pair(2)) : json(200, { ok: true })));

    await api.get("/cart");
    const [, init] = fetchMock.mock.calls.find(([u]) => !isRefresh(String(u)))!;
    expect(bearer(init as RequestInit)).toBe("Bearer access-2");
  });

  it("never sends or refreshes tokens for auth:false calls", async () => {
    tokenStore.set(pair(1));
    const fetchMock = stubFetch(() => unauthorized());
    await expect(api.post("/auth/login", {}, { auth: false })).rejects.toMatchObject({ status: 401 });
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect((fetchMock.mock.calls[0][1] as RequestInit).headers).not.toHaveProperty("Authorization");
  });
});