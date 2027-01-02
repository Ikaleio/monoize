/** OAuth 2 authorization-code sign-in helpers for external identity providers. */

export type OAuthProviderId = "linuxdo" | "github" | "google" | "telegram";

export const OAUTH_PROVIDERS: OAuthProviderId[] = [
  "linuxdo",
  "github",
  "google",
  "telegram",
];

export interface OAuthProviderPublicConfig {
  provider: OAuthProviderId;
  enabled: boolean;
  callback_url: string;
}

export interface OAuthProviderAdminConfig {
  provider: OAuthProviderId;
  enabled: boolean;
  client_id: string;
  client_secret_configured: boolean;
  min_trust_level: number;
  redirect_uri: string;
  callback_url: string;
}

export interface OAuthProviderAdminUpdate {
  enabled: boolean;
  client_id: string;
  client_secret?: string;
  min_trust_level?: number;
  redirect_uri?: string;
}

import { appendProxySessionToken, getProxySessionToken } from "./api";

const API_BASE = "/api/dashboard/auth/oauth";

async function requestJson<T>(path: string, init?: RequestInit): Promise<T> {
  const token = getProxySessionToken();
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    ...(token ? { Authorization: `Bearer ${token}` } : {}),
    ...(init?.headers as Record<string, string> | undefined),
  };
  const response = await fetch(appendProxySessionToken(`${API_BASE}${path}`), {
    ...init,
    headers,
    credentials: "include",
  });
  if (!response.ok) {
    throw new Error(`HTTP ${response.status}`);
  }
  return response.json() as Promise<T>;
}

export function getOAuthPublicProviders(): Promise<OAuthProviderPublicConfig[]> {
  return requestJson<OAuthProviderPublicConfig[]>("/providers");
}

export function getOAuthAdminConfig(
  provider: OAuthProviderId,
): Promise<OAuthProviderAdminConfig> {
  return requestJson<OAuthProviderAdminConfig>(`/${provider}/config`);
}

export function updateOAuthAdminConfig(
  provider: OAuthProviderId,
  input: OAuthProviderAdminUpdate,
): Promise<OAuthProviderAdminConfig> {
  return requestJson<OAuthProviderAdminConfig>(`/${provider}/config`, {
    method: "PUT",
    body: JSON.stringify(input),
  });
}

export async function startOAuthLogin(
  provider: OAuthProviderId,
  sharecode: string,
): Promise<string> {
  const query = sharecode
    ? `?sharecode=${encodeURIComponent(sharecode)}`
    : "";
  const data = await requestJson<{ url: string }>(`/${provider}/start${query}`);
  return data.url;
}

/** Reads the OAuth callback fragment once and strips it from the URL. */
export function consumeOAuthCallback():
  | { kind: "session"; token: string }
  | { kind: "error"; code: string; provider: string; detail: string }
  | null {
  const hash = window.location.hash.replace(/^#/, "");
  if (!hash.includes("oauth_")) return null;
  const params = new URLSearchParams(hash);
  window.history.replaceState(
    null,
    "",
    `${window.location.pathname}${window.location.search}`,
  );
  const token = params.get("oauth_session");
  if (token) return { kind: "session", token };
  return {
    kind: "error",
    code: params.get("oauth_error") ?? "unknown",
    provider: params.get("provider") ?? "linuxdo",
    detail: params.get("detail") ?? "",
  };
}
