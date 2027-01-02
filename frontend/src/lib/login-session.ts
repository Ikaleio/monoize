import { api, DashboardApiError, type User } from "@/lib/api";

type SessionMessage =
  | "auth.errors.accountDisabled"
  | "auth.errors.sessionRejected"
  | "auth.errors.sessionMismatch"
  | "auth.errors.sessionUnconfirmed";

/** The server accepted the operation, but a fresh request could not confirm its session. */
export class SessionConfirmationError extends Error {
  readonly messageKey: SessionMessage;
  readonly transient: boolean;

  constructor(messageKey: SessionMessage, transient = false) {
    super(messageKey);
    this.messageKey = messageKey;
    this.transient = transient;
  }
}

/** Only transport failures and server errors permit retaining a known user. */
export function sessionFailure(error: unknown): SessionConfirmationError {
  if (error instanceof DashboardApiError) {
    if (error.status === 401) {
      return new SessionConfirmationError("auth.errors.sessionRejected");
    }
    if (error.status === 403 && error.code === "forbidden") {
      return new SessionConfirmationError("auth.errors.accountDisabled");
    }
    return new SessionConfirmationError(
      "auth.errors.sessionUnconfirmed",
      error.status !== undefined && error.status >= 500 && error.status < 600,
    );
  }
  return new SessionConfirmationError(
    "auth.errors.sessionUnconfirmed",
    error instanceof TypeError,
  );
}

/** Reject malformed users and prevent a stale cookie from switching accounts. */
export function sessionIdentityError(user: User, expectedId: string) {
  if (typeof user?.id !== "string" || !user.id) {
    return new SessionConfirmationError("auth.errors.sessionUnconfirmed");
  }
  if (user.id !== expectedId) {
    return new SessionConfirmationError("auth.errors.sessionMismatch");
  }
  if (user.enabled === false) {
    return new SessionConfirmationError("auth.errors.accountDisabled");
  }
  if (
    user.enabled !== true ||
    typeof user.username !== "string" ||
    !user.username ||
    !["user", "admin", "super_admin"].includes(user.role)
  ) {
    return new SessionConfirmationError("auth.errors.sessionUnconfirmed");
  }
}

async function fetchSession() {
  try {
    return await api.request<User>("/auth/me", { cache: "no-store" });
  } catch (error) {
    throw sessionFailure(error);
  }
}

/** Recheck the cookie independently of SWR. Only the idempotent read can be retried. */
export async function confirmSession(expectedId: string): Promise<User> {
  let user: User;
  try {
    user = await fetchSession();
  } catch (error) {
    if (!(error instanceof SessionConfirmationError && error.transient))
      throw error;
    user = await fetchSession();
  }
  const invalid = sessionIdentityError(user, expectedId);
  if (invalid) throw invalid;
  return user;
}
