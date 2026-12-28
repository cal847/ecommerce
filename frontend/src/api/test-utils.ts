import { vi } from "vitest";
import { tokenStore } from "./auth/tokens";
import { guestOrders } from "./orders/guestOrders";

export const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

export const pair = (n: number) => ({ access_token: `access-${n}`, refresh_token: `refresh-${n}`, expires_in: 900 });

export const unauthorized = () => json(401, { error: { code: "unauthorized", message: "nope" } });

export function stubFetch(handler: (url: string, init: RequestInit) => Response | Promise<Response>) {
  const fn = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => handler(String(input), init ?? {}));
  vi.stubGlobal("fetch", fn);
  return fn;
}

export const bearer = (init: RequestInit) => (init.headers as Record<string, string>).Authorization;
export const isRefresh = (url: string) => url.endsWith("/auth/refresh");

export function resetAuthState() {
  localStorage.clear();
  tokenStore.clear();
  guestOrders.clear();
  sessionStorage.clear();
}