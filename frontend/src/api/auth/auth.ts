import { api } from "./client";
import { ApiError } from "../errors";
import { tokenStore, type TokenPair } from "./tokens";
import type { IsoDate, Ok, Uuid } from "../types";

export type UserRole = "customer" | "admin" | "rider";

export interface User {
  id: Uuid;
  phone: string | null;
  email: string | null;
  full_name: string | null;
  role: UserRole;
  is_active: boolean;
  email_verified_at: IsoDate | null;
  created_at: IsoDate;
  updated_at: IsoDate;
}

export interface AuthResponse extends TokenPair {
  user: User;
}

export interface Session {
  id: Uuid;
  user_agent: string | null;
  created_at: IsoDate;
  last_used_at: IsoDate;
  current: boolean;
}

export interface RegisterInput {
  full_name: string;
  phone?: string;
  email?: string;
  password: string;
}

export interface LoginInput {
  phone_or_email: string;
  password: string;
}

function startSession(res: AuthResponse): User {
  tokenStore.set(res);
  return res.user;
}

/** The backend answers an expired or used link with a generic 401. Say what actually happened. */
async function withLinkError<T>(call: Promise<T>): Promise<T> {
  try {
    return await call;
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) {
      throw new ApiError(401, "invalid_link", "This link is invalid or has expired. Please request a new one.");
    }
    throw e;
  }
}

export async function register(input: RegisterInput): Promise<User> {
  return startSession(await api.post<AuthResponse>("/auth/register", input, { auth: false }));
}

export async function login(input: LoginInput): Promise<User> {
  return startSession(await api.post<AuthResponse>("/auth/login", input, { auth: false }));
}

/** `idToken` is the credential from Google's sign-in button. */
export async function googleLogin(idToken: string): Promise<User> {
  return startSession(await api.post<AuthResponse>("/auth/google", { id_token: idToken }, { auth: false }));
}

export async function logout(): Promise<void> {
  const refreshToken = tokenStore.getRefresh();
  tokenStore.clear(); // sign out locally first: it must work even when the server can't be reached
  if (!refreshToken) return;
  try {
    await api.post("/auth/logout", { refresh_token: refreshToken }, { auth: false });
  } catch {
    /* the server-side token simply expires on its own; nothing useful to show the user */
  }
}

export const me = () => api.get<User>("/auth/me");

/** Call once at startup. Returns the signed-in user, or null for a guest or an ended session. */
export async function restoreSession(): Promise<User | null> {
  if (!tokenStore.getRefresh()) return null;
  try {
    return await me();
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) return null; // tokens were already cleared
    throw e; // offline or server trouble: let the caller offer a retry
  }
}

// ----- email verification and password reset (the links in the emails open /verify-email and /reset-password) -----

export const verifyEmail = (token: string) =>
  withLinkError(api.post<Ok>("/auth/email/verify", { token }, { auth: false }));

export const resendVerification = (email: string) =>
  api.post<Ok>("/auth/email/resend-verification", { email }, { auth: false });

/** Only accounts with a verified email can reset. Always answers ok, so it never reveals who has an account. */
export const forgotPassword = (email: string) => api.post<Ok>("/auth/password/forgot", { email }, { auth: false });

export const resetPassword = (token: string, newPassword: string) =>
  withLinkError(api.post<Ok>("/auth/password/reset", { token, new_password: newPassword }, { auth: false }));

/** Every other session is signed out; this device gets a fresh pair, which we store. */
export async function changePassword(currentPassword: string, newPassword: string): Promise<void> {
  const pair = await api.post<TokenPair>(
    "/auth/password/change",
    { current_password: currentPassword, new_password: newPassword },
    { retryOn401: false }, // a wrong current password is a 401: don't mistake it for an expired token
  );
  tokenStore.set(pair);
}

// ----- sessions (signed-in devices) -----

export const listSessions = () => api.get<Session[]>("/auth/sessions");

export async function revokeSession(session: Pick<Session, "id" | "current">): Promise<void> {
  await api.delete<Ok>(`/auth/sessions/${session.id}`);
  if (session.current) tokenStore.clear(); // revoking this device is the same as signing out
}

export const revokeOtherSessions = () => api.post<Ok>("/auth/sessions/revoke-others");