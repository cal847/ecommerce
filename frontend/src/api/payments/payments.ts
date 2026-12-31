import { api } from "../auth/client";
import { ApiError } from "../errors";
import { orderAccess, isUuid, type OrderRef, type OrderStatus } from "../orders/orders";
import type { Cents, IsoDate } from "../types";

export type PaymentStatus = "pending" | "succeeded" | "failed" | "cancelled" | "timed_out";

export interface PaymentStatusView {
  order_status: OrderStatus;
  payment_status: PaymentStatus | null; // null = no prompt has been sent yet
  amount_cents: Cents;
  mpesa_receipt: string | null;
  message: string | null; 
  can_retry: boolean;
  attempts_left: number; // at most 3 prompts per order
  payment_expires_at: IsoDate | null;
}

export type PaymentOutcome = "idle" | "waiting" | "paid" | "failed" | "order_closed";

export function paymentOutcome(v: PaymentStatusView): PaymentOutcome {
  if (v.order_status === "cancelled") return "order_closed"; // also when money arrived late: `message` explains
  if (v.order_status !== "pending_payment") return "paid";
  switch (v.payment_status) {
    case null: return "idle";
    case "pending": return "waiting";
    case "succeeded": return "paid";
    default: return "failed"; // failed, cancelled, timed_out: retry if `can_retry`
  }
}

const check = (ref: OrderRef) => {
  if (!isUuid(ref.token)) throw new ApiError(404, "not_found", "We couldn't find an order with those details.");
  return orderAccess(ref);
};

/**
 * Sends the M-Pesa prompt. `payWith` pays from a different number than the order's.
 * 409 = already pending, no attempts left, or the window closed. 502 = M-Pesa is down. 429 = too many prompts to that number.
 */
export function startPayment(ref: OrderRef, payWith?: string): Promise<PaymentStatusView> {
  const { body, auth } = check(ref);
  return api.post<PaymentStatusView>(`/orders/${ref.token}/pay`, { ...body, ...(payWith ? { pay_with: payWith } : {}) }, { auth });
}

export function paymentStatus(ref: OrderRef, signal?: AbortSignal): Promise<PaymentStatusView> {
  const { body, auth } = check(ref);
  return api.post<PaymentStatusView>(`/orders/${ref.token}/payment`, body, { auth, signal });
}

// ---------- waiting for the customer to pay ----------

export interface WaitOptions {
  signal?: AbortSignal; // abort when the screen closes
  onUpdate?: (v: PaymentStatusView) => void;
  intervalMs?: number; // default 4000
  rateLimitMs?: number; // pause after a 429 (default: the server's Retry-After, at least 5s)
  maxWaitMs?: number; // default 3 minutes: the server gives up on a silent payment after 10
}

function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) return reject(signal.reason ?? new DOMException("aborted", "AbortError"));
    const t = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    const onAbort = () => {
      clearTimeout(t);
      reject(signal?.reason ?? new DOMException("aborted", "AbortError"));
    };
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

/**
 * Polls until the attempt settles: paid, failed, or the order closed. Resolves with the final view.
 */
export async function waitForPayment(ref: OrderRef, opts: WaitOptions = {}): Promise<PaymentStatusView> {
  const { signal, onUpdate, intervalMs = 4000, maxWaitMs = 3 * 60_000 } = opts;
  const started = Date.now();
  let failures = 0;

  for (;;) {
    if (Date.now() - started > maxWaitMs) {
      throw new ApiError(0, "timeout", "We haven't received a result yet. Check your M-Pesa messages, or contact the shop.");
    }
    try {
      const view = await paymentStatus(ref, signal);
      failures = 0;
      onUpdate?.(view);
      if (paymentOutcome(view) !== "waiting") return view;
    } catch (e) {
      if (signal?.aborted) throw e;
      if (e instanceof ApiError && e.status === 429) {
        await sleep(opts.rateLimitMs ?? Math.max(5000, (e.retryAfterSecs ?? 0) * 1000), signal);
        continue;
      }
      const transient = e instanceof ApiError && (e.code === "network_error" || e.code === "timeout");
      if (!transient || ++failures >= 5) throw e;
    }
    await sleep(intervalMs, signal);
  }
}