import { api } from "../auth/client";
import { ApiError } from "../errors";
import type { DeliveryStatus, OrderStatus } from "../orders/orders";
import type { IsoDate, Page, Uuid } from "../types";

export interface RiderDelivery {
  id: Uuid;
  order_id: Uuid;
  order_number: number;
  status: DeliveryStatus;
  customer_name: string;
  customer_phone: string;
  delivery_address: string;
  delivery_notes: string | null;
  assigned_at: IsoDate | null;
  delivered_at: IsoDate | null;
}

export type RiderReport = "picked_up" | "delivered" | "failed";

export interface RiderUpdateResult {
  id: Uuid;
  status: DeliveryStatus;
  order_status: OrderStatus;
}

export interface MyDeliveriesParams {
  status?: DeliveryStatus;
  page?: number;
  per_page?: number;
}

export const NOTE_MAX = 500;
const REPORTS: RiderReport[] = ["picked_up", "delivered", "failed"];
const invalid = (message: string) => new ApiError(422, "validation_failed", message);

/** Only three outcomes, and a failure needs a note. Returns the cleaned body. */
export function validateReport(status: RiderReport, note?: string): { status: RiderReport; note?: string } {
  if (!REPORTS.includes(status)) throw invalid("Riders can only report picked up, delivered or failed.");
  const n = note?.trim();
  if (n && [...n].length > NOTE_MAX) throw invalid(`The note can be at most ${NOTE_MAX} characters.`);
  if (status === "failed" && !n) throw invalid("Say why the delivery failed, for example 'customer not answering'.");
  return { status, ...(n ? { note: n } : {}) };
}

export const listMyDeliveries = async (params: MyDeliveriesParams = {}, signal?: AbortSignal) =>
  api.get<Page<RiderDelivery>>("/rider/deliveries", { query: { ...params }, signal });

/**
 * Reports progress. The order's status moves with it: picked_up -> out for delivery, delivered -> delivered,
 */
export async function reportDelivery(id: Uuid, status: RiderReport, note?: string): Promise<RiderUpdateResult> {
  return api.patch<RiderUpdateResult>(`/rider/deliveries/${id}/status`, validateReport(status, note));
}

// ---------- helpers (pure) ----------

export interface RiderAction {
  status: RiderReport;
  label: string;
  needsNote: boolean;
}

/** The buttons a rider should see for a delivery in this state. */
export function nextActions(status: DeliveryStatus): RiderAction[] {
  switch (status) {
    case "assigned":
      return [{ status: "picked_up", label: "Picked up", needsNote: false }];
    case "picked_up":
      return [
        { status: "delivered", label: "Delivered", needsNote: false },
        { status: "failed", label: "Couldn't deliver", needsNote: true },
      ];
    default:
      return [];
  }
}

export const isActive = (d: Pick<RiderDelivery, "status">) => d.status === "assigned" || d.status === "picked_up";