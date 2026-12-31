import { api } from "../auth/client";
import type { Order, OrderStatus, OrderView } from "../orders/orders";
import type { Page, Uuid } from "../types";

export interface AdminOrderFilter {
  status?: OrderStatus;
  q?: string;
  page?: number;
  per_page?: number;
}

export const ADMIN_ORDER_STATUSES: OrderStatus[] = [
  "pending_payment", "paid", "processing", "out_for_delivery", "delivered", "cancelled",
];

/** Rows carry no items: open one with getAdminOrder. */
export const listAdminOrders = async (filter: AdminOrderFilter = {}, signal?: AbortSignal) =>
  api.get<Page<Order>>("/admin/orders", {
    query: { ...filter, q: filter.q?.trim() || undefined },
    signal,
  });

/** Takes the order's id. Includes items and delivery tracking. */
export const getAdminOrder = async (id: Uuid, signal?: AbortSignal) => api.get<OrderView>(`/admin/orders/${id}`, { signal });

/**
 * Marks a paid order as being prepared. Everything else moves automatically: payment, rider assignment,
 * delivery and expiry. 409 if the order is not paid.
 */
export const startProcessing = async (id: Uuid) => api.post<OrderView>(`/admin/orders/${id}/start-processing`);

export const canStartProcessing = (o: Pick<Order, "status">) => o.status === "paid";