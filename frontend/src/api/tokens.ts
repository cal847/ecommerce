const REFRESH_KEY = "shop.refresh_token";
const EXPIRY_SKEW_MS = 30_000; // treat a token as expired a little early

export interface TokenPair {
  access_token: string;
  refresh_token: string;
  expires_in: number; // seconds
}

type Listener = (signedIn: boolean) => void;

let accessToken: string | null = null;
let accessExpiresAt = 0;
let memoryRefresh: string | null = null; // fallback when localStorage is blocked (some private modes)
const listeners = new Set<Listener>();

function readRefresh(): string | null {
  try {
    return localStorage.getItem(REFRESH_KEY);
  } catch {
    return memoryRefresh;
  }
}

function writeRefresh(value: string | null): void {
  memoryRefresh = value;
  try {
    if (value === null) localStorage.removeItem(REFRESH_KEY);
    else localStorage.setItem(REFRESH_KEY, value);
  } catch {
    /* storage blocked: the session simply won't survive a reload */
  }
}

function notify(): void {
  const signedIn = readRefresh() !== null;
  listeners.forEach((l) => l(signedIn));
}

export const tokenStore = {
  /** The access token, or null when we have none or it is about to expire. */
  getAccess(): string | null {
    return accessToken && Date.now() < accessExpiresAt - EXPIRY_SKEW_MS ? accessToken : null;
  },
  getRefresh: readRefresh,
  isSignedIn: (): boolean => readRefresh() !== null,
  set(pair: TokenPair): void {
    accessToken = pair.access_token;
    accessExpiresAt = Date.now() + pair.expires_in * 1000;
    writeRefresh(pair.refresh_token);
    notify();
  },
  clear(): void {
    accessToken = null;
    accessExpiresAt = 0;
    writeRefresh(null);
    notify();
  },
  /** React to sign-in and sign-out (including from another tab). Returns an unsubscribe function. */
  subscribe(listener: Listener): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
};

// Logging out (or in) in another tab changes localStorage here too.
if (typeof window !== "undefined") {
  window.addEventListener("storage", (e) => {
    if (e.key !== REFRESH_KEY) return;
    if (e.newValue === null) {
      accessToken = null;
      accessExpiresAt = 0;
      memoryRefresh = null;
    }
    notify();
  });
}