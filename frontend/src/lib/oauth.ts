import useSWR from "swr";
import { api, DashboardApiError } from "./api";

export const PROVIDERS = {
  apple: "Apple",
  google: "Google",
  github: "GitHub",
  linuxdo: "Linux DO",
  telegram: "Telegram",
  oidc: "OpenID Connect",
} as const;
export type ProviderId = keyof typeof PROVIDERS;
export const providerIds = Object.keys(PROVIDERS) as ProviderId[];

export interface OAuthProvider {
  id: ProviderId;
  name: string;
  signup: boolean;
}
export interface OAuthConfig {
  enabled: boolean;
  signup: boolean;
  client_id: string;
  client_secret: string;
  issuer: string;
  name: string;
  team_id: string;
  key_id: string;
  min_trust_level: number;
}
export interface OAuthSettings {
  password_signup: boolean;
  providers: Partial<Record<ProviderId, OAuthConfig>>;
}
export const emptyProvider: OAuthConfig = {
  enabled: false,
  signup: false,
  client_id: "",
  client_secret: "",
  issuer: "",
  name: "",
  team_id: "",
  key_id: "",
  min_trust_level: 0,
};

export interface Identity {
  provider: ProviderId;
  display_name: string;
  picture: string | null;
}
export interface PendingIdentity {
  identity: Identity;
  suggested: string;
  invite: string;
}
export interface AccountMethods {
  linked: { identity: Identity; enabled: boolean }[];
  has_password: boolean;
  verified: boolean;
}

export function providerName(id: ProviderId, name?: string) {
  return id === "oidc" && name?.trim() ? name.trim() : PROVIDERS[id];
}

export function useAccountMethods() {
  return useSWR(
    "/auth/oauth/identities",
    (path) => api.request<AccountMethods>(path),
    {
      refreshInterval: (data) => (data?.verified ? 30000 : 0),
    },
  );
}

export function usePendingIdentity(active: boolean) {
  return useSWR(
    active ? "/auth/oauth/pending" : null,
    (path) => api.request<PendingIdentity>(path),
    { shouldRetryOnError: false, revalidateOnFocus: false },
  );
}

export async function startOAuth(
  id: ProviderId,
  action: "login" | "link" | "verify",
  invite = "",
  captchaToken?: string,
) {
  const { url } = await api.request<{ url: string }>(
    `/auth/oauth/${id}/start`,
    {
      method: "POST",
      body: JSON.stringify({ action, invite, captcha_token: captchaToken }),
    },
  );
  window.location.assign(url);
}

export function oauthError(error: unknown) {
  const code = error instanceof DashboardApiError ? error.code : error;
  return typeof code === "string" && /^(?:oauth|captcha)_[a-z_]+$/.test(code)
    ? "apiErrors." + code
    : "apiErrors.oauth_provider";
}
