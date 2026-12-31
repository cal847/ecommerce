import { api } from "../auth/client";
import type { PaymentStatus } from "../payments/payments";
import type { Cents, IsoDate, Page, Uuid } from "../types";
import type { MpesaKind } from "./settings";

export type ReviewReason = "order_not_payable" | "amount_mismatch" | "late_after_failure" | "no_result";

export interface AdminPayment {
  id: Uuid;
  order_id: Uuid;
  status: PaymentStatus;
  phone: string;
  amount_cents: Cents; 
  merchant_request_id: string | null;
  checkout_request_id: string | null;
  mpesa_receipt: string | null;
  result_code: number | null;
  result_desc: string | null;
  created_at: IsoDate;
  updated_at: IsoDate;
  kind: MpesaKind;
  shortcode: string;
  till_number: string | null;
  needs_review: boolean;
  review_reason: ReviewReason | null;
}

export interface PaymentFilter {
  problem?: boolean; 
  status?: PaymentStatus;
  page?: number;
  per_page?: number;
}

export interface ReviewGuidance {
  title: string;
  action: string;
}

/** What each flag means and what the shop should do about it. Refunds are done by hand in M-Pesa. */
export const REVIEW_GUIDANCE: Record<ReviewReason, ReviewGuidance> = {
  order_not_payable: {
    title: "Paid after the order closed",
    action: "Money arrived but the order was cancelled or had already expired. Refund the customer in M-Pesa, or contact them to place a new order.",
  },
  amount_mismatch: {
    title: "Wrong amount received",
    action: "The amount paid differs from the order total, so the order was not marked paid. Check the M-Pesa statement, then refund or ask the customer to top up.",
  },
  late_after_failure: {
    title: "Paid after a failure report",
    action: "Safaricom first reported a failure and then a success. The order was not marked paid. Confirm on the M-Pesa statement before acting.",
  },
  no_result: {
    title: "No result received",
    action: "We never got an answer from Safaricom. Look for the payment on the M-Pesa statement: if the money arrived, refund it or fulfil the order by hand.",
  },
};

const FALLBACK: ReviewGuidance = {
  title: "Needs review",
  action: "Check the M-Pesa statement for this payment, then mark it resolved.",
};

export const describeReview = (reason: string | null): ReviewGuidance =>
  (reason && REVIEW_GUIDANCE[reason as ReviewReason]) || FALLBACK;

export const listAdminPayments = async (filter: PaymentFilter = {}, signal?: AbortSignal) =>
  api.get<Page<AdminPayment>>("/admin/payments", { query: { ...filter }, signal });

/**
 * Clears the review flag after the shop has dealt with it (the evidence stays on record). The note is optional.
 */
export async function resolvePayment(id: Uuid, note?: string): Promise<AdminPayment> {
  const n = note?.trim();
  return api.post<AdminPayment>(`/admin/payments/${id}/resolve`, n ? { note: n.slice(0, 500) } : {});
}