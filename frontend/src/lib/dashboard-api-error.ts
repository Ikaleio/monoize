/** Dashboard error details used for localized feedback and HTTP retry decisions. */
export class DashboardApiError extends Error {
  readonly code: string;
  /** Request field the backend rejected, when it names one. */
  readonly param: string | null;
  readonly retryAfterSeconds: number;
  readonly reason?: string;
  readonly status?: number;

  constructor(
    code: string,
    message: string,
    param: string | null = null,
    retryAfterSeconds = 0,
    reason?: string,
    status?: number,
  ) {
    super(message);
    this.name = "DashboardApiError";
    this.code = code;
    this.param = param;
    this.retryAfterSeconds = retryAfterSeconds;
    this.reason = reason;
    this.status = status;
  }

  /** Preserve the HTTP status even when a proxy returns an HTML error page. */
  static async fromResponse(response: Response) {
    const data = await response.json().catch(() => null);
    const error = data?.error;
    return new DashboardApiError(
      error?.code || "request_failed",
      error?.message || error?.code || "Request failed",
      typeof error?.param === "string" ? error.param : null,
      Number(
        error?.retry_after_seconds ?? response.headers.get("Retry-After"),
      ) || 0,
      error?.reason,
      response.status,
    );
  }
}
