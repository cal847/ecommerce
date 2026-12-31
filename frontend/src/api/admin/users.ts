import type { User, UserRole } from "../auth/auth";
import { api } from "../auth/client";
import { ApiError } from "../errors";
import type { Page, Uuid } from "../types";

export interface UserListParams {
  q?: string;
  page?: number;
  per_page?: number;
}

export const USER_ROLES: UserRole[] = ["customer", "rider", "admin"];

export const ROLE_LABEL: Record<UserRole, string> = { customer: "Customer", rider: "Rider", admin: "Admin" };

export const listUsers = async (params: UserListParams = {}, signal?: AbortSignal) => {
  const q = params.q?.trim().slice(0, 100);
  return api.get<Page<User>>("/admin/users", { query: { ...params, q: q || undefined }, signal });
};

/**
 * Changes users' role and signs them out; admin only
 * Refuses with 422 for your own account, and 409 for a rider who still has parcels.
 */
export async function setUserRole(id: Uuid, role: UserRole): Promise<User> {
  if (!USER_ROLES.includes(role)) throw new ApiError(422, "validation_failed", "Choose customer, rider or admin.");
  return api.patch<User>(`/admin/users/${id}/role`, { role });
}

/** Deactivating signs the user out everywhere and blocks login. Refused for yourself, and for a rider with parcels. */
export const setUserActive = async (id: Uuid, isActive: boolean) =>
  api.patch<User>(`/admin/users/${id}/active`, { is_active: isActive });

// ---------- helpers (pure) ----------

export const isSelf = (me: Pick<User, "id"> | null, target: Pick<User, "id">) => me?.id === target.id;

/** Only active riders can be given deliveries. */
export const canDeliver = (u: Pick<User, "role" | "is_active">) => u.role === "rider" && u.is_active;