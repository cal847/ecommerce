import type { Cents, IsoDate, Uuid } from "../types";

const KEY = "shop.guest_orders";
const MAX = 10;
let memory: GuestOrder[] = []; 

export interface GuestOrder {
  token: Uuid;
  phone: string;
  order_number: number;
  total_cents: Cents;
  created_at: IsoDate;
}

const isEntry = (v: unknown): v is GuestOrder => {
  const o = v as Partial<GuestOrder> | null;
  return !!o && typeof o.token === "string" && typeof o.phone === "string" && typeof o.order_number === "number";
};

function read(): GuestOrder[] {
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) return memory;
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter(isEntry) : [];
  } catch {
    return memory;
  }
}

function write(list: GuestOrder[]): void {
  memory = list;
  try {
    localStorage.setItem(KEY, JSON.stringify(list));
  } catch {
    /* the list just won't survive a reload */
  }
}

export const guestOrders = {
  list: read,
  remember(o: { public_token: Uuid; customer_phone: string; order_number: number; total_cents: Cents; created_at: IsoDate }): void {
    const entry: GuestOrder = {
      token: o.public_token, phone: o.customer_phone, order_number: o.order_number,
      total_cents: o.total_cents, created_at: o.created_at,
    };
    write([entry, ...read().filter((e) => e.token !== entry.token)].slice(0, MAX));
  },
  forget: (token: Uuid) => write(read().filter((e) => e.token !== token)),
  /** Phone numbers are personal data: wipe them when someone signs out on a shared device. */
  clear: () => write([]),
};