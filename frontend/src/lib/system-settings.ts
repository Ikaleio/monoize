import type {
  AffinityFailbackMode,
  ModelRedirectRule,
  ProtocolToolRules,
  ToolPriceEntry,
  TransformRuleConfig,
} from "./api";
import type {
  DownstreamWireOptions,
  MediaPolicy,
  ReasoningBudgetTiers,
  ScopedCapabilityOverride,
} from "./request-policies";

/** What to do with a request that is still running when its client leaves. */
export type DisconnectMode = "exact" | "balanced" | "immediate";

export type FailureClass = "persistent" | "rate_limited" | "transient";

export interface FailureClassificationRule {
  status_codes: number[];
  keyword: string;
  class: FailureClass;
}

export interface SmtpSettings {
  smtp_host: string;
  smtp_port: number;
  smtp_security: "tls" | "starttls" | "none";
  smtp_accept_invalid_certs: boolean;
  smtp_username: string;
  smtp_password: string;
  smtp_from: string;
  smtp_proxy_url: string;
}

export interface SystemSettings extends SmtpSettings {
  oauth: import("./oauth").OAuthSettings;
  registration_mode: "open" | "invite" | "closed";
  email_verification_required: boolean;
  captcha_enabled: boolean;
  session_ttl_days: number;
  api_key_max_per_user: number;
  site_name: string;
  site_description: string;
  site_public_origin: string;
  cookie_secure: boolean;
  api_base_url: string;
  global_transforms: TransformRuleConfig[];
  global_media_policy: MediaPolicy;
  global_downstream_wire: DownstreamWireOptions;
  global_capability_overrides: ScopedCapabilityOverride[];
  global_model_redirects: ModelRedirectRule[];
  reasoning_suffix_map: Record<string, string>;
  pricing_model_aliases: Record<string, string>;
  codex_model_ids: string[];
  dashboard_performance_group_ids: string[];
  dashboard_performance_model_ids: string[];
  monoize_active_probe_interval_seconds: number;
  monoize_active_probe_success_threshold: number;
  monoize_active_probe_model?: string | null;
  monoize_active_probe_stream: boolean;
  monoize_affinity_enabled: boolean;
  monoize_affinity_idle_ttl_seconds: number;
  monoize_affinity_failback_mode: AffinityFailbackMode;
  monoize_affinity_failback_delay_seconds: number;
  monoize_passive_failure_threshold: number;
  monoize_passive_cooldown_seconds: number;
  monoize_passive_window_seconds: number;
  monoize_honor_rate_limit: boolean;
  monoize_passive_rate_limit_cooldown_seconds: number;
  monoize_failure_classification_rules: FailureClassificationRule[];
  monoize_request_timeout_ms: number;
  monoize_stream_idle_timeout_ms: number;
  monoize_disconnect_mode: DisconnectMode;
  monoize_protocol_tool_rules: ProtocolToolRules;
  monoize_reasoning_budget_tiers: ReasoningBudgetTiers;
  monoize_request_capture_enabled: boolean;
  monoize_request_capture_max_total_bytes: number;
  monoize_mask_sensitive_info: boolean;
  monoize_ssrf_protection_enabled: boolean;
  monoize_ssrf_allowlist: string[];
  allow_free_when_unpriced: boolean;
  allow_free_when_missing_usage: boolean;
  tool_prices: Record<string, ToolPriceEntry>;
  price_sync_auto_enabled: boolean;
  check_updates: boolean;
  price_sync_new_api_base_url: string;
  price_sync_new_api_token: string;
  updated_at: string;
}

export interface PublicSystemSettings {
  password_signup: boolean;
  login_providers: import("./oauth").OAuthProvider[];
  registration_mode: SystemSettings["registration_mode"];
  email_enabled: boolean;
  email_verification_required: boolean;
  captcha_enabled: boolean;
  cookie_secure: boolean;
  site_name: string;
  site_description: string;
  api_base_url: string;
  cap_api_endpoint: string | null;
}
