/** The feature list of the desktop build. `./index` explains the names. */
import type * as all from "./index";
import type * as own from "./desktop";

export const accounts: boolean = false;
export const apiKeys: boolean = true;
export const groups: boolean = false;
export const prices: boolean = false;
export const billing: boolean = false;
export const usage: boolean = false;
export const announcements: boolean = false;
export const playground: boolean = false;
export const marketplace: boolean = false;
export const clientIps: boolean = false;
export const capture: boolean = false;
export const capabilityRules: boolean = false;
export const customTransforms: boolean = false;
export const serverSettings: boolean = false;
export const profiles: boolean = true;
export const fileKeys: boolean = true;
export const clients: boolean = true;
export const shell: boolean = true;

export const settingEntries: readonly string[] | null = [
  "app_language",
  "app_theme",
  "app_login",
  "app_listen",
  "app_update",
  "app_config_file",
  "codex_model_ids",
  "global_model_redirects",
  "global_media_policy",
  "monoize_ssrf_protection_enabled",
  "monoize_ssrf_allowlist",
  "global_downstream_wire",
  "global_capability_overrides",
  "global_transforms",
  "monoize_request_timeout_ms",
  "monoize_stream_idle_timeout_ms",
  "monoize_mask_sensitive_info",
];

type None<Names extends never> = Names;
/** Does not compile while a name of the console's list is missing here. */
export type MissingFeatures = None<Exclude<keyof typeof all, keyof typeof own>>;
