import type { TFunction } from "i18next";
import * as features from "@/features";
import { policyCounts } from "@/lib/request-policies";
import type {
  ApiKey,
  ApiKeyGroupRoutingMode,
  ModelRedirectRule,
  TransformRuleConfig,
} from "@/lib/api";
import {
  DEFAULT_KEY_BEHAVIOR,
  keyBehaviorFromKey,
  type KeyBehaviorForm,
} from "./key-behavior";

export type KeyFormTab = "general" | "access" | "routing";
export type KeyDialogTarget =
  { mode: "create" } | { mode: "edit"; key: ApiKey };

export interface KeyForm extends KeyBehaviorForm {
  name: string;
  /** Create mode only; null = never expires. */
  expiresInDays: number | null;
  /** Shared toggle for create & edit expiry mode. */
  expiryNever: boolean;
  /** Edit mode only (`YYYY-MM-DD`). */
  expiryDate: string;
  subAccountEnabled: boolean;
  /** Create mode, admins only: USD decimal. */
  initialBalanceUsd: string;
  modelLimits: string[];
  ipWhitelist: string[];
  groupRoutingMode: ApiKeyGroupRoutingMode;
  groupIds: string[];
  maxMultiplier: string;
  transforms: TransformRuleConfig[];
  modelRedirects: ModelRedirectRule[];
}

export const EMPTY_KEY_FORM: KeyForm = {
  name: "",
  expiresInDays: null,
  expiryNever: true,
  expiryDate: "",
  subAccountEnabled: false,
  initialBalanceUsd: "0",
  modelLimits: [],
  ipWhitelist: [],
  groupRoutingMode: "auto",
  groupIds: [],
  maxMultiplier: "",
  transforms: [],
  modelRedirects: [],
  ...DEFAULT_KEY_BEHAVIOR,
};

/** `YYYY-MM-DD` of an instant in the browser's time zone, for `<input type="date">`. */
export function localDateInputValue(iso: string): string {
  const date = new Date(iso);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/** `YYYY-MM-DD` offset by `days` from today in local time. */
export function localDatePlusDays(days: number): string {
  const date = new Date(Date.now() + days * 86_400_000);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/** An edited expiry ends with the selected local day. */
export function endOfLocalDayIso(date: string): string {
  return new Date(`${date}T23:59:59.999`).toISOString();
}

/** The key text shown in the list; search matches this prefix. */
export function displayedKeyPrefix(key: ApiKey): string {
  return key.key ? key.key.slice(0, 12) : key.key_prefix;
}

/** The key text as a cell shows it, or the variable that holds the key. */
export function displayedKey(key: ApiKey): string {
  return features.fileKeys && key.key_env
    ? `$${key.key_env}`
    : `${displayedKeyPrefix(key)}…`;
}

export function keyName(key: { name?: string }, t: TFunction): string {
  return key.name || (features.fileKeys ? t("apiKeys.unnamed") : "");
}

export function formFromKey(key: ApiKey): KeyForm {
  return {
    ...EMPTY_KEY_FORM,
    name: key.name,
    expiryNever: !key.expires_at,
    expiryDate: key.expires_at ? localDateInputValue(key.expires_at) : "",
    subAccountEnabled: key.sub_account_enabled,
    // Keep disabled legacy keys unrestricted instead of re-activating stale stored lists.
    modelLimits: key.model_limits,
    ipWhitelist: key.ip_whitelist,
    groupRoutingMode: key.group_routing_mode ?? "auto",
    groupIds: key.group_ids ?? [],
    maxMultiplier: key.max_multiplier != null ? String(key.max_multiplier) : "",
    transforms: key.transforms ?? [],
    modelRedirects: key.model_redirects ?? [],
    ...keyBehaviorFromKey(key),
  };
}

export function countTabPolicies(form: KeyForm): {
  access: number;
  routing: number;
} {
  const access = [
    form.modelLimits.length > 0,
    form.ipWhitelist.length > 0,
  ].filter(Boolean).length;
  const routing = [
    features.prices && form.maxMultiplier.trim() !== "",
    form.responsesWsMode !== "auto",
    form.modelRedirects.some(
      (rule) => rule.pattern.trim() && rule.replace.trim(),
    ),
    !form.reasoningEnvelopeEnabled,
    features.capture && form.requestCaptureMode === "on",
    form.transforms.length > 0,
    ...Object.values(policyCounts(form.policies)),
  ].filter(Boolean).length;
  return { access, routing };
}

export type KeyFormField =
  | "name"
  | "expiry"
  | "initialBalance"
  | "groups"
  | "maxMultiplier"
  | "transforms";

export type KeyFormErrors = Partial<Record<KeyFormField, string>>;

export const FIELD_ORDER: readonly KeyFormField[] = [
  "name",
  "expiry",
  "groups",
  "initialBalance",
  "maxMultiplier",
  "transforms",
];

export const FIELD_TAB: Record<KeyFormField, KeyFormTab> = {
  name: "general",
  expiry: "general",
  groups: "general",
  initialBalance: "general",
  maxMultiplier: "routing",
  transforms: "routing",
};

export const FIELD_ELEMENT_IDS: Record<KeyFormField, string> = {
  name: "key-name",
  expiry: "key-expires",
  initialBalance: "key-initial-balance",
  groups: "key-groups",
  maxMultiplier: "key-max-multiplier",
  transforms: "key-transforms",
};
