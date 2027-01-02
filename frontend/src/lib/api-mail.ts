import { getCurrentLanguage } from "@/i18n";
import { api, type SystemSettings, type User } from "@/lib/api";

export interface Registration {
  oauth?: boolean;
  username: string;
  password: string;
  invite_code?: string;
  captcha_token?: string;
  email?: string;
  email_code?: string;
}

interface CodeSent {
  retry_after_seconds: number;
}

export interface PasswordResetLink {
  token: string;
  expires_at: string;
}

function post<T = void>(path: string, body: object) {
  return api.request<T>(path, {
    method: "POST",
    headers: { "Accept-Language": getCurrentLanguage() },
    body: JSON.stringify(body),
  });
}

export function testSmtp(to: string, settings: SystemSettings) {
  return post("/settings/smtp/test", {
    to,
    site_name: settings.site_name,
    smtp_host: settings.smtp_host,
    smtp_port: settings.smtp_port,
    smtp_security: settings.smtp_security,
    smtp_accept_invalid_certs: settings.smtp_accept_invalid_certs,
    smtp_username: settings.smtp_username,
    smtp_password: settings.smtp_password,
    smtp_from: settings.smtp_from,
    smtp_proxy_url: settings.smtp_proxy_url,
  });
}

export function sendSignupCode(
  email: string,
  captcha_token: string,
  invite_code?: string,
) {
  return post<CodeSent>("/auth/email-code", {
    email,
    captcha_token,
    invite_code,
  });
}

export function sendVerificationCode() {
  return post<CodeSent>("/auth/email/verify/send", {});
}

export function verifyEmail(code: string) {
  return post<User>("/auth/email/verify", { code });
}

export function requestPasswordReset(email: string, captcha_token: string) {
  return post("/auth/password-reset/request", { email, captcha_token });
}

export function resetPassword(token: string, new_password: string) {
  return post("/auth/password-reset", { token, new_password });
}

export function createResetLink(userId: string) {
  return post<PasswordResetLink>(
    `/users/${encodeURIComponent(userId)}/password-reset-link`,
    {},
  );
}
