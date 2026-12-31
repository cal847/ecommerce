import { api } from "../auth/client";
import type { DeliveryStatus } from "../orders/orders";
import type { Cents, IsoDate, Page, Uuid } from "../types";

export interface AdminDelivery {
  id: Uuid;
  order_id: Uuid; 
  order_number: number;
  status: DeliveryStatus;
  customer_name: string;
  delivery_address: string;
  total_cents: Cents;
  rider_id: Uuid | null;
  rider_name: string | null;
  assigned_at: IsoDate | null;
  created_at: IsoDate; 
}

export interface RiderSummary {
  id: Uuid;
  full_name: string | null;
  phone: string | null;
  active_deliveries: number; 
}

export interface Delivery {
  id: Uuid;
  order_id: Uuid;
  rider_id: Uuid | null;
  status: DeliveryStatus;
  assigned_at: IsoDate | null;
  delivered_at: IsoDate | null;
  notes: string | null;
  created_at: IsoDate;
}

export interface DeliveryFilter {
  /** Default: all but delivered. */
  status?: DeliveryStatus;
  rider_id?: Uuid;
  page?: number;
  per_page?: number;
}

export const listDeliveries = async (filter: DeliveryFilter = {}, signal?: AbortSignal) =>
  api.get<Page<AdminDelivery>>("/admin/deliveries", { query: { ...filter }, signal });

/** Active riders only, with their current workload, so the admin can pick the least busy. */
export const listRiders = async (signal?: AbortSignal) => api.get<RiderSummary[]>("/admin/riders", { signal });

/**
 * Gives a delivery to a rider.
 * Assigning a paid order also moves it to "processing".
 * Also used to reassign after a failed attempt.
 * 409 = the parcel is already out, or the order isn't paid.
 * 422 = that user is not an active rider.
 */
export const assignRider = async (deliveryId: Uuid, riderId: Uuid) =>
  api.post<Delivery>(`/admin/deliveries/${deliveryId}/assign`, { rider_id: riderId });

// ---------- helpers  ----------

/**a delivery can be (re)assigned until the rider has picked it up. */
export const canAssign = (d: Pick<AdminDelivery, "status">) =>
  d.status === "unassigned" || d.status === "assigned" || d.status === "failed";

/** Needs attention: nobody has it, or the last attempt failed. */
export const needsDispatch = (d: Pick<AdminDelivery, "status">) => d.status === "unassigned" || d.status === "failed";

/** Riders sorted by workload then name: the first one is the natural choice. */
export const ridersByAvailability = (riders: RiderSummary[]): RiderSummary[] =>
  [...riders].sort((a, b) => a.active_deliveries - b.active_deliveries || (a.full_name ?? "").localeCompare(b.full_name ?? ""));