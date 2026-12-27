export type KnownErrorCode =
  // sent by the backend
  | "not_found" | "validation_failed" | "unauthorized" | "forbidden" | "conflict"
  | "rate_limited" | "internal_error" | "payment_provider_unavailable"
  // produced by frontend when there is no usable backend answer
  | "network_error" | "timeout" | "bad_response" | "http_error" | "invalid_link";

export type ErrorCode = KnownErrorCode | (string & Record<never, never>);

/** Every failed call throws this. Branch on `code`, show `message`. */
export class ApiError extends Error {
  readonly status: number; // 0 = the request never got an answer
  readonly code: ErrorCode;
  readonly retryAfterSecs: number | null;

  constructor(status: number, code: ErrorCode, message: string, retryAfterSecs: number | null = null) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
    this.retryAfterSecs = retryAfterSecs;
  }
}

export const isApiError = (e: unknown): e is ApiError => e instanceof ApiError;

/** Backend messages are written for customers, so they are safe to display. */
export function errorMessage(e: unknown): string {
  return e instanceof ApiError ? e.message : "Something went wrong. Please try again.";
}