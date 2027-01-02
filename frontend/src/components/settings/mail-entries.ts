import type { TFunction } from "i18next";
import { DashboardApiError, type SystemSettings } from "@/lib/api";
import type { SettingEntry } from "./settings-categories";

export const MAIL_ENTRIES = [
  {
    id: "smtp_host",
    group: "mail",
    labelKey: "mail.host",
    fields: ["smtp_host"],
  },
  {
    id: "smtp_port",
    group: "mail",
    labelKey: "mail.port",
    min: 1,
    fields: ["smtp_port"],
  },
  {
    id: "smtp_security",
    group: "mail",
    labelKey: "mail.encryption",
    descriptionKey: "mail.encryptionHint",
    fields: ["smtp_security"],
  },
  {
    id: "smtp_accept_invalid_certs",
    group: "mail",
    labelKey: "mail.acceptInvalidCerts",
    descriptionKey: "mail.acceptInvalidCertsHint",
    fields: ["smtp_accept_invalid_certs"],
  },
  {
    id: "smtp_username",
    group: "mail",
    labelKey: "mail.username",
    descriptionKey: "mail.credentialsHint",
    fields: ["smtp_username"],
  },
  {
    id: "smtp_password",
    group: "mail",
    labelKey: "mail.password",
    fields: ["smtp_password"],
  },
  {
    id: "smtp_from",
    group: "mail",
    labelKey: "mail.from",
    fields: ["smtp_from"],
  },
  {
    id: "smtp_proxy_url",
    group: "mail",
    labelKey: "mail.proxy",
    descriptionKey: "mail.proxyHint",
    fields: ["smtp_proxy_url"],
  },
  {
    id: "email_verification_required",
    group: "mail",
    labelKey: "mail.requireCode",
    descriptionKey: "mail.requireCodeHint",
    fields: ["email_verification_required"],
  },
  {
    id: "smtp_test",
    group: "mail",
    labelKey: "mail.testRecipient",
    descriptionKey: "mail.testHint",
    helpKeys: ["mail.test"],
    fields: [],
  },
] as const satisfies readonly SettingEntry[];

export function isSmtpHostChanged(
  currentHost: string,
  storedHost?: string,
): boolean {
  const next = currentHost.trim().toLowerCase();
  const prev = (storedHost ?? "").trim().toLowerCase();
  return Boolean(next) && next !== prev;
}

/** Field-specific message for SMTP save/test validation errors, or null for generic fallback. */
export function mailValidationMessage(
  error: unknown,
  settings: Pick<
    SystemSettings,
    "smtp_host" | "smtp_username" | "smtp_password" | "smtp_proxy_url"
  >,
  storedHost: string | undefined,
  t: TFunction,
): string | null {
  if (!(error instanceof DashboardApiError) || !error.param) return null;
  if (error.code.startsWith("oauth_")) return t(`apiErrors.${error.code}`);
  if (
    error.param === "site_public_origin" &&
    error.code === "email_not_configured"
  ) {
    return t("mail.missingField", { label: t("settings.sitePublicOrigin") });
  }
  const entry = MAIL_ENTRIES.find((item) => item.id === error.param);
  if (error.code === "email_not_configured" && entry?.labelKey) {
    return t("mail.missingField", { label: t(entry.labelKey) });
  }
  if (error.code !== "invalid_request") return null;
  const halfCredentials =
    Boolean(settings.smtp_username.trim()) !== Boolean(settings.smtp_password);
  switch (error.param) {
    case "smtp_host":
      return t("mail.hostInvalid");
    case "smtp_from":
      return t("mail.fromInvalid");
    case "smtp_username":
      return halfCredentials ? t("mail.credentialsRequired") : null;
    case "smtp_password":
      if (
        settings.smtp_password === "__set__" &&
        isSmtpHostChanged(settings.smtp_host, storedHost)
      ) {
        return t("mail.newPassword");
      }
      return halfCredentials ? t("mail.credentialsRequired") : null;
    case "smtp_proxy_url":
      return settings.smtp_proxy_url.includes(":__set__@")
        ? t("mail.proxySaved")
        : t("mail.proxyInvalid");
    default:
      return null;
  }
}
