const KEY = "shop.cart_token";
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
let memory: string | null = null; // fallback when localStorage is blocked

function read(): string | null {
  let v: string | null;
  try {
    v = localStorage.getItem(KEY);
  } catch {
    v = memory;
  }
  return v && UUID.test(v) ? v : null;
}

export const cartToken = {
  get: read,
  set(token: string): void {
    if (!UUID.test(token)) return;
    memory = token;
    try {
      localStorage.setItem(KEY, token);
    } catch {
      /* the cart just won't survive a reload */
    }
  },
  clear(): void {
    memory = null;
    try {
      localStorage.removeItem(KEY);
    } catch {}
  },
};