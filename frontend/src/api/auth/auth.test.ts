import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { login, logout, restoreSession, verifyEmail } from "./auth";
import { tokenStore } from "./tokens";
import { json, pair, resetAuthState, stubFetch, unauthorized } from "../test-utils";

beforeEach(resetAuthState);
afterEach(() => vi.unstubAllGlobals());

describe("auth api", () => {
  it("login sends phone_or_email, stores the session and returns the user", async () => {
    const fetchMock = stubFetch(() => json(200, { user: { id: "u1", role: "customer" }, ...pair(1) }));
    await expect(login({ phone_or_email: "0712345678", password: "password123" })).resolves.toMatchObject({ id: "u1" });
    expect(JSON.parse((fetchMock.mock.calls[0][1] as RequestInit).body as string)).toEqual({
      phone_or_email: "0712345678", password: "password123",
    });
    expect(tokenStore.getRefresh()).toBe("refresh-1");
  });

  it("logout signs out locally even when the server is unreachable", async () => {
    tokenStore.set(pair(1));
    stubFetch(() => {
      throw new TypeError("offline");
    });
    await expect(logout()).resolves.toBeUndefined();
    expect(tokenStore.getRefresh()).toBeNull();
  });

  it("restoreSession returns null for a guest without calling the server", async () => {
    const fetchMock = stubFetch(() => json(200, {}));
    await expect(restoreSession()).resolves.toBeNull();
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("restoreSession returns null when the session has ended", async () => {
    tokenStore.set(pair(1));
    stubFetch(() => unauthorized());
    await expect(restoreSession()).resolves.toBeNull();
    expect(tokenStore.isSignedIn()).toBe(false);
  });

  it("explains an expired verification link", async () => {
    stubFetch(() => unauthorized());
    await expect(verifyEmail("old-token")).rejects.toMatchObject({ code: "invalid_link" });
  });
});