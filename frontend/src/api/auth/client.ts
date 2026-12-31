import { ApiError } from "../errors";
import { tokenStore, type TokenPair } from "./tokens";

const BASE_URL = (import.meta.env.VITE_API_URL ?? "http://localhost:8080").replace(/\/+$/, "");
const TIMEOUT_MS = 20_000; // the server gives up at 15s

type Query = Record<string, string | number | boolean | null | undefined>;

export interface RequestOptions {
  method?: "GET" | "POST" | "PATCH" | "DELETE";
  body?: unknown;
  query?: Query;
  headers?: Record<string, string>; // e.g. X-Cart-Token, Idempotency-Key
  /** Send the access token when we have one (default true). Login, register and refresh turn this off. */
  auth?: boolean;
  /** On a 401, refresh the session once and retry (default true). */
  retryOn401?: boolean;
  signal?: AbortSignal;
}

function buildUrl(path: string, query?: Query): string {
  const qs = new URLSearchParams();
  for (const [k, v] of Object.entries(query ?? {})) {
    if (v !== undefined && v !== null) qs.set(k, String(v));
  }
  const s = qs.toString();
  return `${BASE_URL}${path}${s ? `?${s}` : ""}`;
}

async function send(path: string, opts: RequestOptions, token: string | null): Promise<Response> {
  const headers: Record<string, string> = { Accept: "application/json", ...opts.headers };
  if (opts.body !== undefined) headers["Content-Type"] = "application/json";
  if (token) headers.Authorization = `Bearer ${token}`;

  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(new DOMException("timeout", "TimeoutError")), TIMEOUT_MS);
  const forwardAbort = () => controller.abort(opts.signal?.reason);
  if (opts.signal?.aborted) forwardAbort();
  opts.signal?.addEventListener("abort", forwardAbort, { once: true });

  try {
    return await fetch(buildUrl(path, opts.query), {
      method: opts.method ?? "GET",
      headers,
      body: opts.body === undefined ? undefined : JSON.stringify(opts.body),
      signal: controller.signal,
    });
  } catch (e) {
    if (opts.signal?.aborted) throw e; // the caller cancelled on purpose: pass it through untouched
    if (controller.signal.aborted) {
      throw new ApiError(0, "timeout", "The server took too long to respond. Please try again.");
    }
    throw new ApiError(0, "network_error", "Can't reach the server. Check your connection and try again.");
  } finally {
    clearTimeout(timer);
    opts.signal?.removeEventListener("abort", forwardAbort);
  }
}

// ---------- reading the response ----------

function parseRetryAfter(v: string | null): number | null {
  if (!v) return null;
  const n = Number(v);
  return Number.isFinite(n) && n >= 0 ? Math.ceil(n) : null;
}

function fallbackCode(status: number): string {
  if (status === 401) return "unauthorized";
  if (status === 403) return "forbidden";
  if (status === 404) return "not_found";
  if (status === 408) return "timeout";
  if (status === 429) return "rate_limited";
  return status >= 500 ? "internal_error" : "http_error";
}

function fallbackMessage(status: number): string {
  if (status === 401) return "Please sign in to continue.";
  if (status === 403) return "You don't have permission to do that.";
  if (status === 404) return "We couldn't find that.";
  if (status === 408) return "The server took too long to respond. Please try again.";
  if (status === 429) return "Too many requests. Please wait a moment and try again.";
  if (status >= 500) return "Something went wrong on our side. Please try again.";
  return "The request failed. Please try again.";
}

async function toResult<T>(res: Response): Promise<T> {
  const text = res.status === 204 ? "" : await res.text();
  let json: unknown;
  let isJson = false;
  if (text) {
    try {
      json = JSON.parse(text);
      isJson = true;
    } catch {
      /* plain text or an HTML error page */
    }
  }

  if (res.ok) {
    if (text && !isJson) throw new ApiError(res.status, "bad_response", "The server sent a response we couldn't read.");
    return json as T;
  }

  const retryAfter = parseRetryAfter(res.headers.get("retry-after"));
  const err = (json as { error?: { code?: unknown; message?: unknown } } | undefined)?.error;
  if (err && typeof err.code === "string") {
    const message = typeof err.message === "string" ? err.message : fallbackMessage(res.status);
    throw new ApiError(res.status, err.code, message, retryAfter);
  }
  // Not our JSON error shape: the rate limiter's plain-text 429, a proxy page, or the empty-bodied 408.
  throw new ApiError(res.status, fallbackCode(res.status), fallbackMessage(res.status), retryAfter);
}

// ---------- keeping the session alive ----------

let inflight: Promise<boolean> | null = null;

/**
 * Many requests can fail with 401 at the same moment. Refresh tokens rotate and a reused one revokes the
 * whole session, so they must all share ONE refresh call.
 */
function refreshOnce(): Promise<boolean> {
  inflight ??= doRefresh().finally(() => {
    inflight = null;
  });
  return inflight;
}

async function doRefresh(): Promise<boolean> {
  const run = async (): Promise<boolean> => {
    // Read the token only once we hold the lock: another tab may have rotated it while we waited.
    const refreshToken = tokenStore.getRefresh();
    if (!refreshToken) return false;
    try {
      const pair = await request<TokenPair>("/auth/refresh", {
        method: "POST",
        body: { refresh_token: refreshToken },
        auth: false,
      });
      tokenStore.set(pair);
      return true;
    } catch (e) {
      // 401 = the server says this refresh token is finished (expired, revoked, reused): sign out locally.
      if (e instanceof ApiError && e.status === 401) {
        tokenStore.clear();
        return false;
      }
      throw e; // offline, 429 or 5xx: keep the token and show the real problem
    }
  };
  // One refresh at a time across all browser tabs, where the browser supports it.
  return typeof navigator !== "undefined" && navigator.locks
    ? navigator.locks.request("shop-token-refresh", run)
    : run();
}

/** A usable access token, refreshing first when needed. null only for genuine guests. */
async function currentAccessToken(): Promise<string | null> {
  const fresh = tokenStore.getAccess();
  if (fresh) return fresh;
  if (!tokenStore.getRefresh()) return null; // a guest
  // A returning user after a reload (or an expired token). Without this, optional-auth endpoints such as
  // the cart would silently treat them as a guest.
  await refreshOnce();
  return tokenStore.getAccess();
}

export async function request<T>(path: string, opts: RequestOptions = {}): Promise<T> {
  const useAuth = opts.auth !== false;
  let res = await send(path, opts, useAuth ? await currentAccessToken() : null);

  if (res.status === 401 && useAuth && opts.retryOn401 !== false && tokenStore.getRefresh()) {
    if (await refreshOnce()) {
      res = await send(path, opts, tokenStore.getAccess());
    }
  }
  return toResult<T>(res);
}

type Opts = Omit<RequestOptions, "method" | "body">;

export const api = {
  get: <T>(path: string, opts?: Opts) => request<T>(path, { ...opts, method: "GET" }),
  post: <T>(path: string, body?: unknown, opts?: Opts) => request<T>(path, { ...opts, method: "POST", body }),
  patch: <T>(path: string, body?: unknown, opts?: Opts) => request<T>(path, { ...opts, method: "PATCH", body }),
  delete: <T>(path: string, opts?: Opts) => request<T>(path, { ...opts, method: "DELETE" }),
};