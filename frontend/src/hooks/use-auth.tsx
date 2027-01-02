/* eslint-disable react-refresh/only-export-components */
import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useState,
} from "react";
import { mutate as globalMutate } from "swr";
import * as features from "@/features";
import { api, subscribeDashboardUnauthorized } from "@/lib/api";
import type { Registration } from "@/lib/api-mail";
import type { User } from "@/lib/api";
import { LOCAL_USER } from "@/lib/local-user";
import {
  confirmSession,
  SessionConfirmationError,
  sessionFailure,
  sessionIdentityError,
} from "@/lib/login-session";
import { signInWithPasskey } from "@/lib/passkeys";
import { clearAuthenticatedCache, SWR_KEYS, useCurrentUser } from "@/lib/swr";

const USER_REFRESH_INTERVAL_MS = 60000;

interface AuthContextType {
  user: User | null;
  loading: boolean;
  passwordSessionError: SessionConfirmationError | null;
  clearPasswordSessionError: () => void;
  login: (
    username: string,
    password: string,
    captchaToken: string,
  ) => Promise<string | undefined>;
  verifyLogin: (challenge: string, code: string) => Promise<void>;
  finishOAuth: () => Promise<string | undefined>;
  loginWithPasskey: (captchaToken: string) => Promise<void>;
  register: (input: Registration) => Promise<void>;
  changePassword: (
    currentPassword: string,
    newPassword: string,
  ) => Promise<void>;
  logout: () => Promise<void>;
  refreshUser: () => Promise<void>;
}

const AuthContext = createContext<AuthContextType | null>(null);

function useDashboardSession() {
  // Password rotation can unmount Settings before it receives the error.
  const [passwordSessionError, setPasswordSessionError] =
    useState<SessionConfirmationError | null>(null);
  const clearPasswordSessionError = () => setPasswordSessionError(null);
  // isPaused stops polling and focus revalidation after logout or a 401 (DSA9b),
  // so the login page does not keep probing /auth/me. The key stays subscribed
  // so login can write the new user straight into the cache.
  const [sessionActive, setSessionActive] = useState(true);
  const endSession = useCallback(async () => {
    setSessionActive(false);
    // SWR writes its result after onSuccess returns. Clear the cache after that write.
    await Promise.resolve();
    await clearAuthenticatedCache();
  }, []);
  const { data, error, mutate } = useCurrentUser({
    isPaused: () => !sessionActive,
    refreshInterval: USER_REFRESH_INTERVAL_MS,
    onSuccess: (current: User) => {
      if (!passwordSessionError?.transient || !data) return;
      const invalid = sessionIdentityError(current, data.id);
      setPasswordSessionError(invalid ?? null);
      if (invalid) void endSession();
    },
    onError: (cause: unknown) => {
      if (!passwordSessionError?.transient) return;
      const failure = sessionFailure(cause);
      if (failure.transient) return;
      setPasswordSessionError(failure);
      void endSession();
    },
  });
  const sessionUser = sessionActive ? (data ?? null) : null;
  const user = features.accounts ? sessionUser : LOCAL_USER;
  const loading =
    features.accounts && sessionActive && data === undefined && !error;

  useEffect(() => {
    return subscribeDashboardUnauthorized(() => {
      setPasswordSessionError((previous) =>
        previous?.transient
          ? new SessionConfirmationError("auth.errors.sessionRejected")
          : previous,
      );
      void endSession();
    });
  }, [endSession]);

  const adoptSession = async (next: User, passwordChanged = false) => {
    let confirmed: User;
    try {
      if (passwordChanged && sessionUser && next?.id !== sessionUser.id) {
        throw new SessionConfirmationError("auth.errors.sessionMismatch");
      }
      confirmed = await confirmSession(next.id);
    } catch (error) {
      if (passwordChanged && error instanceof SessionConfirmationError) {
        setPasswordSessionError(error);
        // Keep the previously authenticated UI while SWR rechecks the rotated cookie.
        if (error.transient && sessionUser && sessionUser.id === next.id)
          throw error;
      }
      await endSession();
      throw error;
    }
    await clearAuthenticatedCache({ keepCurrentUser: true });
    await globalMutate(SWR_KEYS.ME, confirmed, { revalidate: false });
    clearPasswordSessionError();
    setSessionActive(true);
  };

  const refreshUser = async () => {
    await mutate();
  };

  const logout = async () => {
    try {
      await api.logout();
    } finally {
      clearPasswordSessionError();
      await endSession();
    }
  };

  return {
    user,
    loading,
    passwordSessionError,
    clearPasswordSessionError,
    adoptSession,
    refreshUser,
    logout,
  };
}

/** Share the confirmed dashboard account and its authentication actions across routes. */
export function AuthProvider({ children }: { children: React.ReactNode }) {
  const { adoptSession, ...session } = useDashboardSession();

  const login = async (
    username: string,
    password: string,
    captchaToken: string,
  ) => {
    const response = await api.login(username, password, captchaToken);
    if ("challenge" in response) return response.challenge;
    await adoptSession(response.user);
  };

  const finishOAuth = async () => {
    const response = await api.request<{ user: User } | { challenge: string }>(
      "/auth/oauth/finish",
      { method: "POST" },
    );
    if ("challenge" in response) return response.challenge;
    await adoptSession(response.user);
  };

  const verifyLogin = async (challenge: string, code: string) => {
    const response = await api.verifyLogin(challenge, code);
    await adoptSession(response.user);
  };

  const loginWithPasskey = async (captchaToken: string) => {
    const response = await signInWithPasskey(captchaToken);
    await adoptSession(response.user);
  };

  const register = async (input: Registration) => {
    const response = await api.request<{ user: User }>("/auth/register", {
      method: "POST",
      body: JSON.stringify(input),
    });
    await adoptSession(response.user);
  };

  const changePassword = async (
    currentPassword: string,
    newPassword: string,
  ) => {
    const response = await api.changePassword(currentPassword, newPassword);
    await adoptSession(response.user, true);
  };

  return (
    <AuthContext.Provider
      value={{
        ...session,
        login,
        verifyLogin,
        finishOAuth,
        loginWithPasskey,
        register,
        changePassword,
      }}
    >
      {children}
    </AuthContext.Provider>
  );
}

export function useAuth() {
  const context = useContext(AuthContext);
  if (!context) {
    throw new Error("useAuth must be used within an AuthProvider");
  }
  return context;
}
