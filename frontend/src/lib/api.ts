const API_BASE = "/api/dashboard";

/** Error carrying the backend `error.code` and `error.param`, for code-keyed localized feedback. */
export class DashboardApiError extends Error {
  readonly code: string;
  /** Request field the backend rejected, when it names one. */
  readonly param: string | null;

  constructor(code: string, message: string, param: string | null = null) {
    super(message);
    this.name = "DashboardApiError";
    this.code = code;
    this.param = param;
  }
}

type UnauthorizedHandler = () => void;

const unauthorizedHandlers = new Set<UnauthorizedHandler>();

export function subscribeDashboardUnauthorized(
  handler: UnauthorizedHandler,
): () => void {
  unauthorizedHandlers.add(handler);
  return () => {
    unauthorizedHandlers.delete(handler);
  };
}

function notifyDashboardUnauthorized(): void {
  for (const handler of unauthorizedHandlers) {
    handler();
  }
}

export interface Group {
  id: string;
  name: string;
  description: string;
  is_default: boolean;
  user_selectable: boolean;
  sort_order: number;
  billing_ratio: string;
  created_at: string;
  updated_at: string;
}

export interface Announcement {
  id: string;
  revision: number;
  title: string;
  content: string;
  publish_at_ms: number;
  expires_at_ms: number | null;
}

export type SavedAnnouncement = Pick<Announcement, "id" | "revision" | "publish_at_ms">;

export interface CreateAnnouncement extends Omit<Announcement, "id" | "revision" | "publish_at_ms"> {
  publish_at_ms: number | null;
  site_wide: boolean;
  group_ids: string[];
  user_ids: string[];
}

export interface AnnouncementRow {
  announcement: Announcement;
  site_wide?: boolean;
  group_ids?: string[];
  user_ids?: string[];
  group_count?: number;
  user_count?: number;
}

export interface CreateGroupInput {
  name: string;
  description?: string;
  user_selectable?: boolean;
  sort_order?: number;
  billing_ratio?: string;
}

export interface UpdateGroupInput {
  name?: string;
  description?: string;
  user_selectable?: boolean;
  sort_order?: number;
  billing_ratio?: string;
}

export interface User {
  id: string;
  two_factor_enabled: boolean;
  username: string;
  role: "super_admin" | "admin" | "user";
  created_at: string;
  last_login_at?: string;
  enabled: boolean;
  balance_nano_usd: string;
  balance_usd: string;
  balance_unlimited: boolean;
  email?: string | null;
  group_id: string;
  today_calls?: number;
  today_cost_nano_usd?: string;
  today_cost_usd?: string;
  /** Admin users list only (A11). */
  active_plan_name?: string;
  active_plan_expires_at?: string;
}

export interface Passkey {
  id: string;
  name: string;
  rp_id: string;
}

export interface UpdateUserInput {
  disable_two_factor?: boolean;
  username?: string;
  password?: string;
  role?: User["role"];
  enabled?: boolean;
  balance_nano_usd?: string;
  balance_usd?: string;
  /** Signed delta applied to the locked balance (A6). */
  balance_delta_nano_usd?: string;
  /** Compare-and-set guard for `balance_nano_usd` (A7). */
  expected_balance_nano_usd?: string;
  /** User-visible ledger note (A8). */
  balance_note?: string;
  balance_unlimited?: boolean;
  email?: string | null;
  group_id?: string;
}

export interface BillingPlan {
  id: string;
  name: string;
  description: string;
  limit_5h_nano_usd: string | null;
  limit_24h_nano_usd: string | null;
  limit_7d_nano_usd: string | null;
  limit_30d_nano_usd: string | null;
  group_ids: string[];
  multiplier: string;
  listed: boolean;
  prices: BillingPlanPrice[];
  created_at: string;
  updated_at: string;
}

export interface BillingPlanPrice {
  id: string;
  price_nano_usd: string;
  price_usd: string;
  duration_seconds: number;
  created_at: string;
}

export interface BillingPlanPriceInput {
  price_nano_usd?: string;
  price_usd?: string;
  duration_seconds: number;
}

export interface BillingPlanInput {
  name: string;
  description: string;
  limit_5h_nano_usd: string | null;
  limit_24h_nano_usd: string | null;
  limit_7d_nano_usd: string | null;
  limit_30d_nano_usd: string | null;
  group_ids: string[];
  multiplier: string;
  listed: boolean;
  prices: BillingPlanPriceInput[];
}

export interface BillingPlanWindowUsage {
  limit_nano_usd: string;
  used_nano_usd: string;
  remaining_nano_usd: string;
  next_reset_at: string | null;
}

export interface BillingPlanSubscription {
  id: string;
  user_id: string;
  plan_id: string;
  price_id: string | null;
  plan_name: string;
  plan_description: string;
  group_ids: string[];
  multiplier: string;
  price_nano_usd: string | null;
  starts_at: string;
  expires_at: string;
  windows: {
    five_hour: BillingPlanWindowUsage | null;
    twenty_four_hour: BillingPlanWindowUsage | null;
    seven_day: BillingPlanWindowUsage | null;
    thirty_day: BillingPlanWindowUsage | null;
  };
}

export interface AuthResponse {
  user: User;
}

export type Phase = "request" | "response";

export type TransformScope = "provider" | "global" | "api_key";

export interface TransformRuleConfig {
  transform: string;
  enabled: boolean;
  models?: string[] | null;
  phase: Phase;
  config: Record<string, unknown>;
}

export interface TransformRegistryItem {
  type_id: string;
  supported_phases: Phase[];
  supported_scopes: TransformScope[];
  config_schema: Record<string, unknown>;
  name: Record<string, string>;
  description: Record<string, string>;
  // Marker fields present only on custom js: items (custom-js-transforms.spec.md CJS-REG-2)
  custom?: boolean;
  visibility?: CustomTransformVisibility;
}

export type CustomTransformVisibility = "admin" | "user";

export interface CustomTransform {
  id: string;
  name: string;
  description: string;
  author: string;
  source: string;
  enabled: boolean;
  visibility: CustomTransformVisibility;
  phases: Phase[];
  scopes: TransformScope[];
  config_schema: Record<string, unknown>;
  created_at: string;
  updated_at: string;
}

/** One chain owner referencing a custom transform (custom-js-transforms.spec.md CJS-API-6). */
export interface CustomTransformReference {
  kind: "provider" | "global" | "api_key";
  id: string;
  name: string;
  owner_user_id?: string;
  owner_username?: string;
}

/** Referencing chains keyed by `js:` transform id; unreferenced ids are absent. */
export type CustomTransformReferences = Record<string, CustomTransformReference[]>;

export interface ModelRedirectRule {
  pattern: string;
  replace: string;
}

export type RequestCaptureMode =
  "off" | "capture-all" | "capture-only-abnormal";

/** Per-key capture retention (RCD-C5a, `request-capture-dumps.spec.md`). */
export type RequestCaptureRetention = "5m" | "1h" | "24h" | "7d";

export interface ApiKey {
  id: string;
  name: string;
  key_prefix: string;
  key: string;
  created_at: string;
  expires_at?: string;
  last_used_at?: string;
  enabled: boolean;
  sub_account_enabled: boolean;
  sub_account_balance_nano_usd: string;
  sub_account_balance_usd: string;
  model_limits_enabled: boolean;
  model_limits: string[];
  ip_whitelist: string[];
  use_user_group: boolean;
  group_ids: string[];
  max_multiplier?: string | null;
  transforms: TransformRuleConfig[];
  model_redirects: ModelRedirectRule[];
  reasoning_envelope_enabled: boolean;
  request_capture_mode: RequestCaptureMode;
  request_capture_retention: RequestCaptureRetention;
}

export type ApiKeyCreated = ApiKey;

export interface CreateApiKeyInput {
  name: string;
  expires_in_days?: number;
  sub_account_enabled?: boolean;
  sub_account_balance_nano_usd?: string;
  model_limits_enabled?: boolean;
  model_limits?: string[];
  ip_whitelist?: string[];
  use_user_group?: boolean;
  group_ids?: string[];
  max_multiplier?: string;
  transforms?: TransformRuleConfig[];
  model_redirects?: ModelRedirectRule[];
  reasoning_envelope_enabled?: boolean;
  request_capture_mode?: RequestCaptureMode;
  request_capture_retention?: RequestCaptureRetention;
}

export interface UpdateApiKeyInput {
  name?: string;
  enabled?: boolean;
  sub_account_enabled?: boolean;
  sub_account_balance_nano_usd?: string;
  expected_sub_account_balance_nano_usd?: string;
  model_limits_enabled?: boolean;
  model_limits?: string[];
  ip_whitelist?: string[];
  use_user_group?: boolean;
  group_ids?: string[];
  max_multiplier?: string | null;
  transforms?: TransformRuleConfig[];
  /** `null` clears the expiry (TM-UPD-0). */
  expires_at?: string | null;
  model_redirects?: ModelRedirectRule[];
  reasoning_envelope_enabled?: boolean;
  request_capture_mode?: RequestCaptureMode;
  request_capture_retention?: RequestCaptureRetention;
}

export type FailureClass = "persistent" | "rate_limited" | "transient";

export interface FailureClassificationRule {
  status_codes: number[];
  keyword: string;
  class: FailureClass;
}

export type RuntimeValue = string | number | null;

export interface RuntimeSettings {
  node: string;
  local: string;
  nodes: string[];
  sqlite: boolean;
  revision: string | null;
  values: Record<string, RuntimeValue>;
  defaults: Record<string, string | number>;
  bounds: Record<string, [number, number]>;
  secrets: string[];
  configured: string[];
}

export interface SystemSettings {
  registration_enabled: boolean;
  captcha_enabled: boolean;
  session_ttl_days: number;
  api_key_max_per_user: number;
  site_name: string;
  site_description: string;
  api_base_url: string;
  global_transforms: TransformRuleConfig[];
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
  monoize_enable_estimated_billing: boolean;
  /** Per provider type: `field`, `!field`, `*`, `!*`; the last matching entry decides. */
  monoize_extra_fields_whitelist: Record<string, string[]>;
  monoize_billing_sensitive_fields: string[];
  monoize_protocol_tool_rules: ProtocolToolRules;
  monoize_reasoning_budget_tiers: ReasoningBudgetTiers;
  monoize_strip_cross_protocol_nested_extra: boolean;
  monoize_request_capture_enabled: boolean;
  monoize_request_capture_max_total_bytes: number;
  monoize_mask_sensitive_info: boolean;
  allow_free_when_unpriced: boolean;
  allow_free_when_missing_usage: boolean;
  tool_prices: Record<string, ToolPriceEntry>;
  price_sync_auto_enabled: boolean;
  price_sync_new_api_base_url: string;
  price_sync_new_api_token: string;
  recharge_public_origin: string;
  updated_at: string;
}

// Recharge system (recharge-system.spec.md §9)

/** RC-A1 user-facing channel object; never contains config_json. */
export interface RechargeChannel {
  id: string;
  name: string;
  type_id: string;
  currency: string;
  usd_rate: string;
  min_credit_usd: string;
  max_credit_usd: string;
  pay_scale: number;
}

export type RechargeOrderStatus =
  "pending" | "succeeded" | "failed" | "expired" | "refunded";

/** RC-A3 order object; `username` present only for admin callers. */
export interface RechargeOrder {
  id: string;
  user_id: string;
  username?: string | null;
  payment_channel_id: string;
  channel_type_id: string;
  channel_name: string;
  status: RechargeOrderStatus;
  credit_nano_usd: string;
  credit_usd: string;
  pay_currency: string;
  pay_amount: string;
  usd_rate: string;
  provider_order_id: string | null;
  error_code: string | null;
  paid_at: string | null;
  expires_at: string;
  created_at: string;
}

export interface RechargeOrdersResponse {
  orders: RechargeOrder[];
  total: number;
}

export interface CreateRechargeOrderInput {
  payment_channel_id: string;
  credit_nano_usd?: string;
  credit_usd?: string;
}

export interface CreateRechargeOrderResponse {
  order: RechargeOrder;
  payment: { kind: "redirect"; url: string };
}

export interface RechargeOrdersFilter {
  status?: RechargeOrderStatus;
  username?: string;
}

/** RC-A5 ledger entry; `username` present only for admin callers. */
export interface LedgerEntry {
  id: string;
  user_id: string;
  username?: string | null;
  kind: string;
  delta_nano_usd: string;
  delta_usd: string;
  balance_after_nano_usd: string | null;
  meta_json: Record<string, unknown>;
  created_at: string;
}

export interface LedgerResponse {
  entries: LedgerEntry[];
  total: number;
}

/** §9.2 admin channel object; secret config fields are masked to "". */
export interface PaymentChannel {
  id: string;
  name: string;
  type_id: string;
  enabled: boolean;
  currency: string;
  usd_rate: string;
  min_credit_usd: string;
  max_credit_usd: string;
  config: Record<string, string>;
  sort_order: number;
  created_at: string;
  updated_at: string;
}

export interface CreatePaymentChannelInput {
  name: string;
  type_id: string;
  currency: string;
  usd_rate: string;
  min_credit_usd?: string;
  max_credit_usd?: string;
  enabled?: boolean;
  sort_order?: number;
  config: Record<string, string>;
}

export interface UpdatePaymentChannelInput {
  name?: string;
  usd_rate?: string;
  min_credit_usd?: string;
  max_credit_usd?: string;
  enabled?: boolean;
  sort_order?: number;
  config?: Record<string, string>;
}

export type ToolPriceUnit = "1k_calls" | "minute" | "session";

export interface ToolPriceObject {
  usd: string | number;
  per: ToolPriceUnit;
  minimum_units?: number;
}

export type ToolPriceEntry = number | string | ToolPriceObject;

export type BillingMode = "per_token" | "per_request" | "tiered_expr" | "catalog";

export interface BillingExprTier {
  when_input_tokens_lte?: number | null;
  input_usd_per_1m: string;
  output_usd_per_1m?: string | null;
  cache_read_usd_per_1m?: string | null;
  cache_write_usd_per_1m?: string | null;
  cache_write_1h_usd_per_1m?: string | null;
  cache_write_30m_usd_per_1m?: string | null;
  cache_write_12h_usd_per_1m?: string | null;
  reasoning_usd_per_1m?: string | null;
}

export interface BillingExprServiceTier {
  tiers: BillingExprTier[];
}

export type CatalogCondition = Record<string, unknown>;
export type CatalogFactor = string | { [scope: string]: CatalogFactor };
export interface CatalogMultiplier {
  when: CatalogCondition;
  factor: CatalogFactor;
}

export interface CatalogRate {
  price: string;
  unit?: string;
  reasoning?: string;
  cache?: {
    read?: string;
    write?: string | Record<string, string>;
    explicit?: { read?: string; write?: string | Record<string, string> };
  };
  overrides?: (Partial<CatalogRate> & { when: CatalogCondition })[];
}
export interface CatalogModality {
  input?: CatalogRate;
  output?: CatalogRate;
}

export interface CatalogCost {
  text?: CatalogModality;
  image?: CatalogModality;
  audio?: CatalogModality;
  video?: CatalogModality;
  web_search?: CatalogRate;
  multipliers?: CatalogMultiplier[];
}

export interface CatalogQuote {
  at: string;
  rates: CatalogCost;
  multipliers: CatalogMultiplier[];
}

export interface BillingExpr extends CatalogCost {
  tiers?: BillingExprTier[];
  service_tiers?: Record<string, BillingExprServiceTier>;
  /** Regional multiplier per `inference_geo`, as a decimal string (`{"us": "1.1"}`). */
  geo_multipliers?: Record<string, string>;
}

export interface ModelPriceRecord {
  model_id: string;
  billing_mode: BillingMode;
  input_usd_per_1m: string | null;
  output_usd_per_1m: string | null;
  cache_read_usd_per_1m: string | null;
  cache_write_usd_per_1m: string | null;
  cache_write_1h_usd_per_1m: string | null;
  cache_write_30m_usd_per_1m: string | null;
  cache_write_12h_usd_per_1m: string | null;
  reasoning_usd_per_1m: string | null;
  per_request_usd: string | null;
  billing_expr: BillingExpr | null;
  catalog_quote?: CatalogQuote;
  catalog_quote_error?: "holiday_calendar_unavailable";
  source: string;
  locked_fields: string[];
  raw_json: Record<string, unknown>;
  enabled: boolean;
  updated_at: string;
}

export interface UpsertModelPriceInput {
  billing_mode?: BillingMode;
  input_usd_per_1m?: string | null;
  output_usd_per_1m?: string | null;
  cache_read_usd_per_1m?: string | null;
  cache_write_usd_per_1m?: string | null;
  cache_write_1h_usd_per_1m?: string | null;
  cache_write_30m_usd_per_1m?: string | null;
  cache_write_12h_usd_per_1m?: string | null;
  reasoning_usd_per_1m?: string | null;
  per_request_usd?: string | null;
  billing_expr?: BillingExpr | null;
  locked_fields?: string[];
  enabled?: boolean;
}

export interface PriceSyncRun {
  id: string;
  source: string;
  status: "running" | "success" | "failed";
  started_at: string;
  finished_at: string | null;
  inserted: number;
  updated: number;
  skipped: number;
  deleted: number;
  error: string | null;
  detail_json: Record<string, unknown>;
}

export type PriceSyncSource = "models_dev" | "openrouter" | "new_api";

export interface PriceSyncChange {
  model_id: string;
  kind: "insert" | "update" | "delete" | "skip";
  fields?: string[];
  /** Stored values of the changed fields (update, delete). */
  before?: Record<string, unknown>;
  /** Values apply writes (insert, update). */
  after?: Record<string, unknown>;
}

// model-pricing.spec.md MP-A6 preview payload.
export interface PriceSyncPreview {
  source: PriceSyncSource;
  /** MP-A7 applies exactly this snapshot until `expires_at`. */
  preview_id: string;
  expires_at: string;
  insert: number;
  update: number;
  skip: number;
  delete: number;
  changes: PriceSyncChange[];
  truncated?: boolean;
}

/** MP-A4a: an enabled Provider/Channel pair serving an unpriced model. */
export interface UnpricedModelSource {
  provider_id: string;
  provider_name: string;
  channel_id: string;
  channel_name: string;
}

export interface UnpricedModels {
  models: string[];
  sources: Record<string, UnpricedModelSource[]>;
}

export interface PublicSystemSettings {
  registration_enabled: boolean;
  captcha_enabled: boolean;
  site_name: string;
  site_description: string;
  api_base_url: string;
  cap_api_endpoint: string | null;
}

export interface DashboardStats {
  user_count: number | null;
  my_api_keys_count: number;
  providers_count: number;
  config_providers_count: number;
  current_user: User;
}

export interface DashboardGroupsResponse {
  groups: Group[];
}

export interface ConfigOverview {
  server: {
    listen: string;
    metrics_path: string;
    unknown_fields_policy: string;
  };
  database: {
    dsn: string;
  };
  routing?: {
    providers_count: number;
  };
  providers?: Array<{
    id: string;
    type: string;
    has_base_url: boolean;
    model_count: number;
    member_count: number;
  }>;
}

export interface MonoizeModelEntry {
  redirect: string | null;
  multiplier: string;
}

export interface MonoizeChannel {
  id: string;
  name: string;
  provider_type: ProviderType;
  base_url: string;
  weight: number;
  enabled: boolean;
  passive_failure_count_threshold_override?: number | null;
  passive_cooldown_seconds_override?: number | null;
  passive_window_seconds_override?: number | null;
  passive_rate_limit_cooldown_seconds_override?: number | null;
  honor_rate_limit_override?: boolean | null;
  models: Record<string, MonoizeModelEntry>;
  active_probe_interval_seconds_override?: number | null;
  active_probe_success_threshold_override?: number | null;
  active_probe_model_override?: string | null;
  active_probe_stream_override?: boolean | null;
  affinity_enabled_override?: boolean | null;
  affinity_idle_ttl_seconds_override?: number | null;
  affinity_failback_mode_override?: AffinityFailbackMode | null;
  affinity_failback_delay_seconds_override?: number | null;
  proxy_url?: string | null;
  extra_headers?: Record<string, string> | null;
  session_affinity_auto?: boolean | null;
  websocket_supported?: boolean | null;
  responses?: ResponsesOptions | null;
  chat_dialect?: ChatDialect | null;
  model_overrides: ChannelModelOverride[];
  _healthy?: boolean;
  _last_success_at?: string | null;
  _health_status?: "healthy" | "unhealthy";
  _unhealthy_models?: string[];
  _next_recovery_at?: string | null;
}

export interface ProviderModelRuntimeChannel {
  channel_id: string;
  channel_name: string;
  next_recovery_at?: string;
}

export interface ProviderModelRuntimeStatus {
  model: string;
  availability_status: "healthy" | "degraded" | "unavailable";
  eligible_channel_count: number;
  available_channel_count: number;
  breaker_channels: ProviderModelRuntimeChannel[];
  pricing_status: "complete" | "partial" | "missing";
  unpriced_channels: ProviderModelRuntimeChannel[];
}

export type ProviderType =
  | "responses"
  | "chat_completion"
  | "messages"
  | "gemini"
  | "openai_image"
  | "openrouter_image"
  | "replicate"
  | "system_one"
  | "openai_decisions";
export type ChatDialect = "openai" | "deepseek" | "openrouter" | "vercel" | "generic";
export type AffinityFailbackMode = "sticky" | "prefer_higher_priority";

/** Upstream settings for a Responses Channel or an explicit Responses model override. */
export interface ResponsesOptions {
  dialect?: "standard" | "codex";
  transport?: "follow" | "prefer_ws" | "http";
  multiplex?: boolean | null;
  continuation?: boolean | null;
  fork?: boolean | null;
  auto_prefix?: boolean;
  min_warm_connections?: number;
}

/** Per-model override inside a Channel; last matching `api_type` wins and `capabilities` overlay member-wise. */
export interface ChannelModelOverride {
  /** Case-sensitive glob on the requested model; absent matches every model of the Channel. */
  pattern?: string;
  /** Only with `pattern`. */
  api_type?: ProviderType;
  /** Only when `api_type` is `chat_completion`; absent there means `generic`. */
  chat_dialect?: ChatDialect;
  /** Only when `api_type` is `responses`. Defaults do not inherit Channel options. */
  responses?: ResponsesOptions | null;
  capabilities?: CapabilityPatch;
}
export interface Provider {
  id: string;
  name: string;
  channels: MonoizeChannel[];
  max_retries: number;
  channel_max_retries: number;
  channel_retry_interval_ms: number;
  circuit_breaker_enabled: boolean;
  per_model_circuit_break: boolean;
  transforms: TransformRuleConfig[];
  honor_rate_limit_override?: boolean | null;
  active_probe_interval_seconds_override?: number | null;
  active_probe_success_threshold_override?: number | null;
  active_probe_model_override?: string | null;
  active_probe_stream_override?: boolean | null;
  request_timeout_ms_override?: number | null;
  extra_fields_whitelist?: string[] | null;
  strip_cross_protocol_nested_extra?: boolean | null;
  group_ids: string[];
  allow_free_when_unpriced_override?: boolean | null;
  allow_free_when_missing_usage_override?: boolean | null;
  enabled: boolean;
  priority: number;
  created_at: string;
  updated_at: string;
  unpriced_model_count?: number;
  unpriced_model_ids?: string[];
  model_runtime_statuses?: ProviderModelRuntimeStatus[];
  live_usage?: {
    window_seconds: 60;
    rpm: number;
    tpm: number;
  };
}

export interface CreateMonoizeChannelInput {
  id?: string;
  name: string;
  provider_type: ProviderType;
  base_url: string;
  api_key?: string;
  weight?: number;
  enabled?: boolean;
  passive_failure_count_threshold_override?: number | null;
  passive_cooldown_seconds_override?: number | null;
  passive_window_seconds_override?: number | null;
  passive_rate_limit_cooldown_seconds_override?: number | null;
  honor_rate_limit_override?: boolean | null;
  models: Record<string, MonoizeModelEntry>;
  active_probe_interval_seconds_override?: number | null;
  active_probe_success_threshold_override?: number | null;
  active_probe_model_override?: string | null;
  active_probe_stream_override?: boolean | null;
  affinity_enabled_override?: boolean | null;
  affinity_idle_ttl_seconds_override?: number | null;
  affinity_failback_mode_override?: AffinityFailbackMode | null;
  affinity_failback_delay_seconds_override?: number | null;
  proxy_url?: string | null;
  extra_headers?: Record<string, string> | null;
  session_affinity_auto?: boolean | null;
  websocket_supported?: boolean | null;
  /** Omit to keep an existing Responses Channel's options. Send null to reset them. */
  responses?: ResponsesOptions | null;
  chat_dialect?: ChatDialect | null;
  /** Absent on update keeps the stored list. */
  model_overrides?: ChannelModelOverride[];
}

export interface CreateProviderInput {
  name: string;
  channels: CreateMonoizeChannelInput[];
  max_retries?: number;
  channel_max_retries?: number;
  channel_retry_interval_ms?: number;
  circuit_breaker_enabled?: boolean;
  per_model_circuit_break?: boolean;
  transforms?: TransformRuleConfig[];
  honor_rate_limit_override?: boolean | null;
  active_probe_interval_seconds_override?: number | null;
  active_probe_success_threshold_override?: number | null;
  active_probe_model_override?: string | null;
  active_probe_stream_override?: boolean | null;
  request_timeout_ms_override?: number | null;
  extra_fields_whitelist?: string[] | null;
  strip_cross_protocol_nested_extra?: boolean | null;
  group_ids?: string[];
  allow_free_when_unpriced_override?: boolean | null;
  allow_free_when_missing_usage_override?: boolean | null;
  enabled?: boolean;
  priority?: number;
}

export interface UpdateProviderInput {
  expected_updated_at?: string;
  name?: string;
  channels?: CreateMonoizeChannelInput[];
  max_retries?: number;
  channel_max_retries?: number;
  channel_retry_interval_ms?: number;
  circuit_breaker_enabled?: boolean;
  per_model_circuit_break?: boolean;
  transforms?: TransformRuleConfig[];
  honor_rate_limit_override?: boolean | null;
  active_probe_interval_seconds_override?: number | null;
  active_probe_success_threshold_override?: number | null;
  active_probe_model_override?: string | null;
  active_probe_stream_override?: boolean | null;
  request_timeout_ms_override?: number | null;
  extra_fields_whitelist?: string[] | null;
  strip_cross_protocol_nested_extra?: boolean | null;
  group_ids?: string[];
  allow_free_when_unpriced_override?: boolean | null;
  allow_free_when_missing_usage_override?: boolean | null;
  enabled?: boolean;
  priority?: number;
}

// Model capability rules (admin; `/api/dashboard/model-capabilities/*`).

export type ProviderProtocol =
  | "responses"
  | "chat_completion"
  | "messages"
  | "gemini"
  | "openai_image"
  | "openrouter_image"
  | "replicate";
export type ReasoningEffort =
  | "none"
  | "minimal"
  | "low"
  | "medium"
  | "high"
  | "xhigh"
  | "max"
  | (string & {});
export type ReasoningStyle = "unsupported" | "effort" | "adaptive_effort" | "budget";
export type DisabledThinkingWire = "disabled" | "between_tools" | "omit";
export type MaxTokensField = "max_completion_tokens" | "max_tokens";
/** `[major, minor]`. */
export type ModelVersion = [number, number];

export interface ReasoningBudgetTiers {
  minimal: number;
  low: number;
  medium: number;
  high: number;
  xhigh: number;
  max: number;
}

export interface SamplingConstraints {
  allow_temperature?: boolean;
  allow_top_p?: boolean;
  allow_top_k?: boolean;
  /** Whether top_k stays allowed while thinking is active. */
  thinking_allow_top_k?: boolean;
  thinking_temperature?: number;
  thinking_top_p_min?: number;
  thinking_top_p_max?: number;
}

export interface RuleMatcher {
  protocol?: ProviderProtocol;
  /** Applies only when `protocol` is `chat_completion`. */
  chat_dialect?: ChatDialect;
  exact_model?: string;
  glob_pattern?: string;
  family?: string;
  min_version?: ModelVersion;
  max_version_exclusive?: ModelVersion;
  required_tags: string[];
  excluded_tags: string[];
}

/** Every key is optional; an absent key leaves the earlier layer's value unchanged. */
export interface CapabilityPatch {
  reasoning_style?: ReasoningStyle;
  supported_efforts?: ReasoningEffort[];
  disabled_thinking_wire?: DisabledThinkingWire;
  budget_min?: number;
  budget_max?: number;
  budget_can_disable?: boolean;
  effort_budgets?: ReasoningBudgetTiers;
  sampling?: SamplingConstraints;
  rejects_forced_tool_choice_with_adaptive?: boolean;
  default_max_tokens?: number;
  supports_explicit_cache_breakpoints?: boolean;
  requires_call_signatures?: boolean;
  supports_media_resolution?: boolean;
  image_output?: boolean;
  image_sizes?: string[];
  extended_image_ratios?: boolean;
  responses_image_tool_model_passthrough?: boolean;
  stream_options_include_usage?: boolean;
  max_tokens_field?: MaxTokensField;
  chat_reasoning_details?: boolean;
  /** Dotted key path in the Chat assistant message for raw reasoning. */
  chat_reasoning_path?: string;
  /** Dotted key path in the Chat assistant message for the reasoning summary. */
  chat_reasoning_summary_path?: string;
  /** Dotted key path in the Chat assistant message for encrypted reasoning. */
  chat_encrypted_reasoning_path?: string;
  /** Dotted key path in each Chat tool call for its signature. */
  chat_tool_call_signature_path?: string;
  /** Merged into the Chat request body when the request asks for visible reasoning. */
  chat_reasoning_summary_request?: Record<string, unknown>;
}

export interface ModelCapabilityRule {
  id: string;
  enabled: boolean;
  priority: number;
  matcher: RuleMatcher;
  patch: CapabilityPatch;
  description?: string;
}

export type CapabilityRuleOrigin = "builtin" | "builtin_override" | "custom";

export interface CapabilityRuleView extends ModelCapabilityRule {
  origin: CapabilityRuleOrigin;
  builtin_default: ModelCapabilityRule | null;
  updated_at: string | null;
}

export type UpsertCapabilityRuleInput = Omit<ModelCapabilityRule, "id">;

export interface ModelAliasRule {
  id: string;
  enabled: boolean;
  priority: number;
  pattern: string;
  target_model: string;
  description?: string;
}

export interface ModelAliasView extends ModelAliasRule {
  updated_at: string;
}

export type UpsertModelAliasInput = Omit<ModelAliasRule, "id">;

export interface ParsedModelId {
  raw: string;
  canonical: string;
  family: string;
  version?: ModelVersion;
  tags: string[];
}

export interface ResolvedModelCapabilities {
  reasoning_style: ReasoningStyle;
  supported_efforts: ReasoningEffort[];
  disabled_thinking_wire: DisabledThinkingWire;
  budget_min?: number;
  budget_max?: number;
  budget_can_disable: boolean;
  /** Absent: the global `monoize_reasoning_budget_tiers` apply. */
  effort_budgets?: ReasoningBudgetTiers;
  sampling: SamplingConstraints;
  rejects_forced_tool_choice_with_adaptive: boolean;
  default_max_tokens?: number;
  supports_explicit_cache_breakpoints: boolean;
  requires_call_signatures: boolean;
  supports_media_resolution: boolean;
  image_output: boolean;
  image_sizes: string[];
  extended_image_ratios: boolean;
  responses_image_tool_model_passthrough: boolean;
  stream_options_include_usage: boolean;
  max_tokens_field: MaxTokensField;
  chat_reasoning_details: boolean;
  /** The Chat wire paths below: absent keeps the dialect's built-in handling. */
  chat_reasoning_path?: string;
  chat_reasoning_summary_path?: string;
  chat_encrypted_reasoning_path?: string;
  chat_tool_call_signature_path?: string;
  chat_reasoning_summary_request?: Record<string, unknown>;
}

export interface CapabilityResolution {
  parsed: ParsedModelId;
  /** Applied rules in application order. */
  matched_rule_ids: string[];
  capabilities: ResolvedModelCapabilities;
}

export interface ResolveCapabilitiesInput {
  model: string;
  protocol: ProviderProtocol;
  chat_dialect?: ChatDialect;
  channel_overrides?: CapabilityPatch;
}

export interface ProtocolToolRuleSet {
  exact_types: string[];
  prefixes: string[];
  /** Also accept `<type>_YYYYMMDD` versioned names. */
  dated_versions: boolean;
}

export interface ProtocolToolRules {
  responses: ProtocolToolRuleSet;
  messages: ProtocolToolRuleSet;
  chat_completion: ProtocolToolRuleSet;
  gemini: ProtocolToolRuleSet;
}

export interface ModelMetadataRecord {
  model_id: string;
  models_dev_provider?: string;
  mode?: string;
  max_input_tokens?: number;
  max_output_tokens?: number;
  max_tokens?: number;
  raw_json: Record<string, unknown>;
  source: string;
  updated_at: string;
}

// Marketplace rows join the enabled `model_prices` row on `model_id`
// (model-marketplace.spec.md §3); prices are decimal strings already
// multiplied by `price_ratio` (the ratio of the row's pricing group, MM-D4; "1" for admins).
export interface MarketplaceModelRecord extends ModelMetadataRecord {
  input_usd_per_1m: string | null;
  output_usd_per_1m: string | null;
  per_request_usd: string | null;
  billing_mode: BillingMode | null;
  billing_expr: BillingExpr | null;
  catalog_quote?: CatalogQuote;
  catalog_quote_error?: "holiday_calendar_unavailable";
  /** Group names through which the caller can route to this model. */
  groups: string[];
  price_ratio: string;
}

export interface UpsertModelMetadataInput {
  source?: "manual" | "models_dev";
  models_dev_provider?: string | null;
  mode?: string | null;
  max_input_tokens?: number | null;
  max_output_tokens?: number | null;
  max_tokens?: number | null;
}

export interface ModelMetadataSyncResult {
  success: boolean;
  upserted: number;
  skipped: number;
  fetched_at: string;
}

export interface RequestLogProvider {
  id?: string;
  name?: string;
  multiplier?: string;
}

export interface RequestLogChannel {
  id?: string;
  name?: string;
}

export interface RequestLogUser {
  id: string;
  username?: string;
}

export interface RequestLogApiKey {
  id?: string;
  name?: string;
}

export interface RequestLogTokens {
  input?: number;
  output?: number;
  cache_read?: number;
  cache_creation?: number;
  tool_prompt?: number;
  reasoning?: number;
  accepted_prediction?: number;
  rejected_prediction?: number;
}

export interface RequestLogTiming {
  duration_ms?: number | string | null;
  ttfb_ms?: number | string | null;
}

export interface RequestLogBilling {
  charge_nano_usd?: string;
  breakdown?: Record<string, unknown>;
}

export interface RequestLogError {
  code?: string;
  message?: string;
  http_status?: number;
}

export interface RequestLogAffinity {
  hit?: boolean;
  key_hash?: string;
  target?: string;
}

export interface RequestLogTriedProvider {
  attempt_number?: number;
  provider_id: string;
  channel_id: string;
  provider_name?: string | null;
  channel_name?: string | null;
  error: string;
  upstream_status?: number | null;
  upstream_code?: string | null;
  upstream_type?: string | null;
  upstream_param?: string | null;
  duration_ms?: number | null;
}

export interface RequestLog {
  session_ids?: string[];
  id: string;
  request_id?: string;
  created_at: string;
  status: string;
  is_stream: boolean;
  model: string;
  upstream_model?: string;
  upstream_response_model?: string;
  effective_provider_type?: string;
  request_kind?: string;
  reasoning_effort?: string;
  request_ip?: string;
  tried_providers?: RequestLogTriedProvider[];
  session_affinity_value?: string | null;
  provider: RequestLogProvider;
  channel: RequestLogChannel;
  affinity?: RequestLogAffinity;
  user: RequestLogUser;
  api_key: RequestLogApiKey;
  tokens: RequestLogTokens;
  timing: RequestLogTiming;
  billing: RequestLogBilling;
  usage?: Record<string, unknown>;
  error: RequestLogError;
  has_capture?: boolean;
}

export interface CaptureTransformChainEntry {
  scope: "provider" | "global" | "api_key";
  transform: string;
  phase: "request" | "response";
}

export interface CaptureFrameTruncation {
  truncated?: boolean;
  omitted_frames?: number;
  omitted_bytes?: number;
  retained_frames?: number;
  retained_bytes?: number;
}

export interface CaptureAttempt {
  attempt_number: number;
  provider_id: string;
  channel_id?: string | null;
  provider_type: string;
  logical_model: string;
  upstream_model: string;
  upstream_path: string;
  raw_input: unknown;
  transformed_urp_request: unknown;
  upstream_request: unknown;
  downstream_response?: unknown;
  /** URP non-stream reconstruction of a pass-through stream (RCD-D10a). */
  reconstructed_urp_response?: unknown;
  downstream_sse_frames?: string[] | null;
  downstream_sse_frames_truncation?: CaptureFrameTruncation;
  transform_chain?: CaptureTransformChainEntry[] | null;
  /** Number of transform entries redacted for non-admin viewers (RCV-A10). */
  hidden_transforms?: number;
  error?: unknown;
}

export interface CaptureDump {
  version: number;
  request_id?: string | null;
  created_at: string;
  api_key_id: string;
  user_id: string;
  downstream_protocol: string;
  is_stream: boolean;
  attempts: CaptureAttempt[];
  capture_truncation?: Record<string, unknown>;
}

export interface RequestCaptureDetail {
  request_id: string;
  file_name: string;
  created_at: string;
  size_bytes: number;
  owner: { id: string; username?: string | null };
  dump: CaptureDump;
}

export interface AdminOverviewNode {
  role: string;
  version: string;
  started_at: string;
  uptime_seconds: number;
  listen: string;
  metrics_path: string;
  database_backend: string;
  database_dsn_redacted: string;
  upstream_proxy_url?: string | null;
}

export interface AdminOverviewReplicaNode {
  id: string;
  hostname: string;
  listen: string;
  version: string;
  started_at: string;
  last_seen_at: string;
  uptime_seconds: number;
  spool_pending_count: number;
  spool_pending_bytes: number;
  stale: boolean;
}

export interface AdminOverviewReplica {
  ingest_enabled: boolean;
  spool_pending_count: number;
  spool_pending_bytes: number;
  replicas: AdminOverviewReplicaNode[];
}

export interface AdminOverviewSpend {
  window: string;
  window_hours: number;
  time_from: string;
  time_to: string;
  calls: number;
  cost_nano_usd: string;
}

export interface AdminOverviewSystem {
  pending_request_logs: number;
  sse_connections: number;
  channel_health_entries: number;
  channel_affinity_entries: number;
  routing_config_revision: string;
}

export interface AdminOverviewUserRanking {
  user_id: string;
  username?: string | null;
  call_count: number;
  cost_nano_usd: string;
}

export interface AdminOverviewChannelHealth {
  provider_id: string;
  provider_name: string;
  channel_id: string;
  channel_name: string;
  enabled: boolean;
  weight: number;
  session_affinity_auto: boolean;
  healthy: boolean;
  last_success_at?: number | null;
  next_recovery_at: number | null;
  probe_success_count: number;
  last_probe_at?: number | null;
  unhealthy_models: string[];
  window_calls: number;
  window_cost_nano_usd: string;
}

export interface AdminOverview {
  node: AdminOverviewNode;
  replica: AdminOverviewReplica;
  system: AdminOverviewSystem;
  spend: AdminOverviewSpend;
  users_ranking: AdminOverviewUserRanking[];
  channel_health: AdminOverviewChannelHealth[];
}

export interface UsageRange {
  from: number;
  to: number;
  model?: string;
  key?: string;
}

export interface UsagePeriod extends UsageRange {
  previous: number;
  step: number;
}

export interface UsageBucket {
  bucket: number;
  model: string;
  key: string;
  calls: number;
  errors: number;
  input: number;
  output: number;
  read: number;
  write: number;
  /** Nano-USD: cache read, ordinary input, cache write, output, other. */
  fees: [string, string, string, string, string];
}

export interface PersonalUsage {
  boundaries: number[];
  has_any_request: boolean;
  buckets: UsageBucket[];
  models: string[];
  keys: Record<string, string | null>;
  sessions: {
    id: string;
    key: string;
    model: string;
    first: number;
    last: number;
    calls: number;
    cost: string;
  }[];
}

export interface UsageRequest {
  id: string;
  request_id: string | null;
  at: number;
  model: string;
  key: string;
  session: string | null;
  status: string;
  input: number | null;
  output: number | null;
  read: number | null;
  ttfb: number | null;
  duration: number | null;
  effort: string | null;
  cost: string | null;
}

export interface UsageDrilldown extends UsageRange {
  failed?: boolean;
  session?: string;
  series?: string;
}

export interface UsagePage {
  calls: number;
  errors: number;
  cost: string;
  rows: UsageRequest[];
  series: (Pick<UsageRequest, "at" | "input" | "read" | "ttfb"> & {
    ordinal: number;
    cumulative: string;
  })[];
}

export type DashboardPerformanceBrickStatus =
  "up" | "degraded" | "down" | "empty";

export interface DashboardPerformanceBrick {
  index: number;
  status: DashboardPerformanceBrickStatus;
}

export interface DashboardPerformanceGroup {
  id: string;
  name: string;
  bricks: DashboardPerformanceBrick[];
  avg_ttft_ms: number | null;
  avg_tps: number | null;
}

export interface DashboardPerformanceModel {
  id: string;
  bricks: DashboardPerformanceBrick[];
  avg_ttft_ms: number | null;
  avg_tps: number | null;
}

export interface DashboardPerformance {
  groups: DashboardPerformanceGroup[];
  models: DashboardPerformanceModel[];
  brick_count: number;
  window_hours: number;
  time_from: string;
  time_to: string;
}

// Rolling 60-second own-usage aggregate (user-live-usage.spec.md LU-6).
export interface UserLiveUsage {
  window_seconds: number;
  rpm: number;
  tpm: number;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_hit_rate: number | null;
}

export interface RequestLogsFilter {
  request_id?: string;
  session_id?: string;
  trace_id?: string;
  usage?: string;
  model?: string;
  status?: string;
  api_key_id?: string;
  channel_id?: string;
  username?: string;
  search?: string;
  time_from?: string;
  time_to?: string;
  scope?: "self";
}

export interface RequestLogsResponse {
  data: RequestLog[];
  next_cursor?: string;
}

export interface RequestLogSummary {
  total: number;
  total_charge_nano_usd: string;
}

export interface ChannelTestResult {
  success: boolean;
  latency_ms: number;
  model: string;
  stream: boolean;
  http_status: number | null;
  error_code: string | null;
  error_type: string | null;
  error: string | null;
}

export interface FetchChannelModelsInput {
  provider_type: ProviderType;
  base_url: string;
  api_key?: string;
  provider_id?: string;
  channel_id?: string;
  proxy_url?: string | null;
}

export interface ProbeChannelWebsocketInput extends FetchChannelModelsInput {
  model?: string;
}

export interface ProbeChannelWebsocketResult {
  supported: boolean;
  http_status: number | null;
  warmup: "skipped" | "ok" | "protocol_error";
  error: string | null;
}

class ApiClient {
  private async request<T>(
    path: string,
    options: RequestInit = {},
  ): Promise<T> {
    const headers: Record<string, string> = {
      "Content-Type": "application/json",
      ...(options.headers as Record<string, string>),
    };

    const response = await fetch(`${API_BASE}${path}`, {
      ...options,
      headers,
      credentials: "include",
    });

    const data = await response.json();

    if (!response.ok) {
      if (response.status === 401 && data.error?.code === "unauthorized") {
        notifyDashboardUnauthorized();
      }
      throw new DashboardApiError(
        data.error?.code || "request_failed",
        data.error?.message || data.error?.code || "Request failed",
        typeof data.error?.param === "string" ? data.error.param : null,
      );
    }

    return data;
  }

  async pendingAnnouncement() {
    return this.request<{
      now_ms: number;
      next_publish_at_ms: number | null;
      item: Announcement | null;
    }>("/announcements");
  }

  announcementEvents() {
    return new EventSource(`${API_BASE}/announcements/stream`);
  }

  async listAnnouncements(admin: boolean): Promise<{ now_ms: number; items: AnnouncementRow[] }> {
    if (admin) return this.request("/admin/announcements");
    const { now_ms, items } = await this.request<{ now_ms: number; items: Announcement[] }>(
      "/announcements/history",
    );
    return { now_ms, items: items.map((announcement) => ({ announcement })) };
  }

  async createAnnouncement(input: CreateAnnouncement) {
    return this.request<SavedAnnouncement>("/admin/announcements", {
      method: "POST",
      body: JSON.stringify(input),
    });
  }

  async updateAnnouncement({ id, revision }: Announcement, input: CreateAnnouncement) {
    return this.request<SavedAnnouncement>(
      `/admin/announcements/${encodeURIComponent(id)}?revision=${revision}`,
      { method: "PUT", body: JSON.stringify(input) },
    );
  }

  async deleteAnnouncement({ id, revision }: Announcement) {
    return this.request(`/admin/announcements/${encodeURIComponent(id)}?revision=${revision}`, { method: "DELETE" });
  }

  async acknowledgeAnnouncement({ id, revision }: Announcement) {
    return this.request(`/announcements/${encodeURIComponent(id)}/ack?revision=${revision}`, { method: "POST" });
  }

  // Auth
  async register(
    username: string,
    password: string,
    captchaToken: string,
  ): Promise<AuthResponse> {
    return this.request("/auth/register", {
      method: "POST",
      body: JSON.stringify({ username, password, captcha_token: captchaToken }),
    });
  }

  async login(
    username: string,
    password: string,
    captchaToken: string,
  ): Promise<AuthResponse | { two_factor_required: true; challenge: string }> {
    return this.request("/auth/login", {
      method: "POST",
      body: JSON.stringify({ username, password, captcha_token: captchaToken }),
    });
  }

  async verifyLogin(challenge: string, code: string): Promise<AuthResponse> {
    return this.request("/auth/login/2fa", {
      method: "POST",
      body: JSON.stringify({ challenge, code }),
    });
  }

  listPasskeys(): Promise<Passkey[]> {
    return this.request("/auth/passkeys");
  }

  startPasskeyRegistration(name: string, password: string) {
    return this.request<{ ticket: string; options: PublicKeyCredentialCreationOptionsJSON }>(
      "/auth/passkeys/register/start", { method: "POST", body: JSON.stringify({ name, password }) },
    );
  }

  finishPasskeyRegistration(ticket: string, credential: PublicKeyCredential): Promise<Passkey> {
    return this.request("/auth/passkeys/register/finish", {
      method: "POST", body: JSON.stringify({ ticket, credential: credential.toJSON() }),
    });
  }

  startPasskeyLogin(captchaToken: string) {
    return this.request<{ ticket: string; options: PublicKeyCredentialRequestOptionsJSON }>(
      "/auth/passkeys/login/start", { method: "POST", body: JSON.stringify({ captcha_token: captchaToken }) },
    );
  }

  finishPasskeyLogin(ticket: string, credential: PublicKeyCredential): Promise<AuthResponse> {
    return this.request("/auth/passkeys/login/finish", {
      method: "POST", body: JSON.stringify({ ticket, credential: credential.toJSON() }),
    });
  }

  renamePasskey(id: string, name: string) {
    return this.request(`/auth/passkeys/${id}`, { method: "PUT", body: JSON.stringify({ name }) });
  }

  deletePasskey(id: string) {
    return this.request(`/auth/passkeys/${id}`, { method: "DELETE" });
  }

  async setupTwoFactor(password: string): Promise<{ secret: string; uri: string }> {
    return this.request("/auth/2fa/setup", {
      method: "POST",
      body: JSON.stringify({ password }),
    });
  }

  async manageTwoFactor(action: "confirm" | "regenerate" | "disable", code: string): Promise<{ recovery_codes?: string[] }> {
    return this.request("/auth/2fa", {
      method: "POST",
      body: JSON.stringify({ action, code }),
    });
  }

  async logout(): Promise<void> {
    await this.request("/auth/logout", { method: "POST" });
  }

  async me(): Promise<User> {
    return this.request("/auth/me");
  }

  async changePassword(
    currentPassword: string,
    newPassword: string,
  ): Promise<AuthResponse> {
    return this.request("/auth/password", {
      method: "PUT",
      body: JSON.stringify({
        current_password: currentPassword,
        new_password: newPassword,
      }),
    });
  }

  // Users
  async listUsers(): Promise<User[]> {
    return this.request("/users");
  }

  async getUser(id: string): Promise<User> {
    return this.request(`/users/${id}`);
  }

  async createUser(
    username: string,
    password: string,
    role?: string,
    group_id?: string,
  ): Promise<User> {
    return this.request("/users", {
      method: "POST",
      body: JSON.stringify({ username, password, role, group_id }),
    });
  }

  async updateUser(id: string, updates: UpdateUserInput): Promise<User> {
    return this.request(`/users/${id}`, {
      method: "PUT",
      body: JSON.stringify(updates),
    });
  }

  /** Admin read-only list of another user's keys; `key` is always "" (TM-ADM-LIST-1). */
  async listUserApiKeys(userId: string): Promise<ApiKey[]> {
    return this.request(`/users/${encodeURIComponent(userId)}/api-keys`);
  }

  // Billing plans
  async listBillingPlans(): Promise<BillingPlan[]> {
    return this.request("/billing-plans");
  }

  async createBillingPlan(input: BillingPlanInput): Promise<BillingPlan> {
    return this.request("/billing-plans", {
      method: "POST",
      body: JSON.stringify(input),
    });
  }

  async updateBillingPlan(
    id: string,
    input: BillingPlanInput,
  ): Promise<{ success: boolean }> {
    return this.request(`/billing-plans/${id}`, {
      method: "PUT",
      body: JSON.stringify(input),
    });
  }

  async deleteBillingPlan(id: string): Promise<{ success: boolean }> {
    await this.request(`/billing-plans/${id}`, { method: "DELETE" });
    return { success: true };
  }

  async listBillingPlanMarketplace(): Promise<BillingPlan[]> {
    return this.request("/billing-plans/marketplace");
  }

  async getBillingPlanSubscription(): Promise<BillingPlanSubscription | null> {
    return this.request("/billing-plan-subscription");
  }

  async getUserBillingPlanSubscription(
    userId: string,
  ): Promise<BillingPlanSubscription | null> {
    return this.request(`/users/${userId}/billing-plan-subscription`);
  }

  async assignUserBillingPlanSubscription(
    userId: string,
    planId: string,
    durationSeconds: number,
  ): Promise<BillingPlanSubscription> {
    return this.request(`/users/${userId}/billing-plan-subscription`, {
      method: "PUT",
      body: JSON.stringify({
        plan_id: planId,
        duration_seconds: durationSeconds,
      }),
    });
  }

  async revokeUserBillingPlanSubscription(
    userId: string,
  ): Promise<{ success: boolean }> {
    return this.request(`/users/${userId}/billing-plan-subscription`, {
      method: "DELETE",
    });
  }

  async purchaseBillingPlan(
    planId: string,
    priceId: string,
  ): Promise<BillingPlanSubscription> {
    return this.request(`/billing-plans/${planId}/purchase`, {
      method: "POST",
      body: JSON.stringify({ price_id: priceId }),
    });
  }

  async updateMe(updates: { email?: string | null }): Promise<User> {
    return this.request("/auth/me", {
      method: "PUT",
      body: JSON.stringify(updates),
    });
  }

  async deleteUser(id: string): Promise<void> {
    await this.request(`/users/${id}`, { method: "DELETE" });
  }

  // API Keys
  async listApiKeys(): Promise<ApiKey[]> {
    return this.request("/tokens");
  }

  async getApiKey(id: string): Promise<ApiKey> {
    return this.request(`/tokens/${id}`);
  }

  async createApiKey(input: CreateApiKeyInput): Promise<ApiKeyCreated> {
    return this.request("/tokens", {
      method: "POST",
      body: JSON.stringify(input),
    });
  }

  async updateApiKey(id: string, input: UpdateApiKeyInput): Promise<ApiKey> {
    return this.request(`/tokens/${id}`, {
      method: "PUT",
      body: JSON.stringify(input),
    });
  }

  async deleteApiKey(id: string): Promise<void> {
    await this.request(`/tokens/${id}`, { method: "DELETE" });
  }

  async batchDeleteApiKeys(
    ids: string[],
  ): Promise<{ success: boolean; deleted_count: number }> {
    return this.request("/tokens/batch-delete", {
      method: "POST",
      body: JSON.stringify({ ids }),
    });
  }

  async transferToSubAccount(
    keyId: string,
    input: { amount_nano_usd?: string; amount_usd?: string },
  ): Promise<{
    success: boolean;
    api_key_balance_nano_usd: string;
    user_balance_nano_usd: string;
  }> {
    return this.request(`/tokens/${keyId}/transfer`, {
      method: "POST",
      body: JSON.stringify(input),
    });
  }

  // Settings
  getRuntimeSettings(node: string) {
    const query = node ? "?node=" + encodeURIComponent(node) : "";
    return this.request<RuntimeSettings>("/settings/runtime" + query);
  }

  updateRuntimeSettings({ node, revision }: RuntimeSettings, changes: Record<string, RuntimeValue>) {
    return this.request<RuntimeSettings>("/settings/runtime", {
      method: "PUT",
      body: JSON.stringify({ node, revision, changes }),
    });
  }

  async getSettings(): Promise<SystemSettings> {
    return this.request("/settings");
  }

  async updateSettings(
    settings: Partial<SystemSettings>,
  ): Promise<SystemSettings> {
    return this.request("/settings", {
      method: "PUT",
      body: JSON.stringify(settings),
    });
  }

  async getPublicSettings(): Promise<PublicSystemSettings> {
    return this.request("/settings/public");
  }

  // Dashboard
  async getStats(): Promise<DashboardStats> {
    return this.request("/stats");
  }

  async getConfigOverview(): Promise<ConfigOverview> {
    return this.request("/config");
  }

  async listDashboardGroups(): Promise<DashboardGroupsResponse> {
    return this.request("/groups");
  }

  // Groups registry (admin CRUD)
  async createGroup(input: CreateGroupInput): Promise<Group> {
    return this.request("/groups", {
      method: "POST",
      body: JSON.stringify(input),
    });
  }

  async updateGroup(id: string, input: UpdateGroupInput): Promise<Group> {
    return this.request(`/groups/${encodeURIComponent(id)}`, {
      method: "PUT",
      body: JSON.stringify(input),
    });
  }

  async reorderGroups(groupIds: string[]): Promise<{ success: boolean }> {
    return this.request("/groups/reorder", {
      method: "POST",
      body: JSON.stringify({ group_ids: groupIds }),
    });
  }

  async deleteGroup(id: string): Promise<{ success: boolean }> {
    return this.request(`/groups/${encodeURIComponent(id)}`, {
      method: "DELETE",
    });
  }

  // Providers
  async listProviders(): Promise<Provider[]> {
    return this.request("/providers");
  }

  async getProvider(id: string): Promise<Provider> {
    return this.request(`/providers/${id}`);
  }

  async createProvider(input: CreateProviderInput): Promise<Provider> {
    return this.request("/providers", {
      method: "POST",
      body: JSON.stringify(input),
    });
  }

  async updateProvider(
    id: string,
    input: UpdateProviderInput,
  ): Promise<Provider> {
    return this.request(`/providers/${id}`, {
      method: "PUT",
      body: JSON.stringify(input),
    });
  }

  async deleteProvider(id: string): Promise<void> {
    await this.request(`/providers/${id}`, { method: "DELETE" });
  }

  async reorderProviders(providerIds: string[], expectedUpdatedAt?: Record<string, string>): Promise<{ success: boolean; updated_at?: string | null }> {
    return this.request("/providers/reorder", {
      method: "POST",
      body: JSON.stringify({
        provider_ids: providerIds,
        ...(expectedUpdatedAt ? { expected_updated_at: expectedUpdatedAt } : {}),
      }),
    });
  }

  async setChannelEnabled(providerId: string, channelId: string, enabled: boolean, expectedUpdatedAt?: string): Promise<Provider> {
    return this.request(`/providers/${providerId}/channels/${channelId}/enabled`, {
      method: "PUT",
      body: JSON.stringify({ enabled, ...(expectedUpdatedAt ? { expected_updated_at: expectedUpdatedAt } : {}) }),
    });
  }

  async getTransformRegistry(): Promise<TransformRegistryItem[]> {
    return this.request("/transforms/registry");
  }

  async listCustomTransforms(): Promise<CustomTransform[]> {
    const response = await this.request<{ transforms: CustomTransform[] }>(
      "/custom-transforms",
    );
    return response.transforms;
  }

  async listCustomTransformReferences(): Promise<CustomTransformReferences> {
    const response = await this.request<{ references: CustomTransformReferences }>(
      "/custom-transforms/references",
    );
    return response.references;
  }

  async createCustomTransform(source: string): Promise<CustomTransform> {
    return this.request("/custom-transforms", {
      method: "POST",
      body: JSON.stringify({ source }),
    });
  }

  async updateCustomTransform(
    id: string,
    input: { source?: string; enabled?: boolean },
  ): Promise<CustomTransform> {
    return this.request(`/custom-transforms/${encodeURIComponent(id)}`, {
      method: "PUT",
      body: JSON.stringify(input),
    });
  }

  async deleteCustomTransform(id: string): Promise<void> {
    await this.request(`/custom-transforms/${encodeURIComponent(id)}`, {
      method: "DELETE",
    });
  }

  async listModelMetadata(): Promise<ModelMetadataRecord[]> {
    return this.request("/model-metadata");
  }

  async getModelMetadata(modelId: string): Promise<ModelMetadataRecord> {
    return this.request(`/model-metadata/${encodeURIComponent(modelId)}`);
  }

  async upsertModelMetadata(
    modelId: string,
    input: UpsertModelMetadataInput,
  ): Promise<ModelMetadataRecord> {
    return this.request(`/model-metadata/${encodeURIComponent(modelId)}`, {
      method: "PUT",
      body: JSON.stringify(input),
    });
  }

  async deleteModelMetadata(modelId: string): Promise<{ success: boolean }> {
    return this.request(`/model-metadata/${encodeURIComponent(modelId)}`, {
      method: "DELETE",
    });
  }

  async syncModelMetadataFromModelsDev(): Promise<ModelMetadataSyncResult> {
    return this.request("/model-metadata/sync/models-dev", {
      method: "POST",
    });
  }

  async listModelPrices(): Promise<ModelPriceRecord[]> {
    return this.request("/model-prices");
  }

  async upsertModelPrice(
    modelId: string,
    input: UpsertModelPriceInput,
  ): Promise<ModelPriceRecord> {
    return this.request(`/model-prices/${encodeURIComponent(modelId)}`, {
      method: "PUT",
      body: JSON.stringify(input),
    });
  }

  async deleteModelPrice(modelId: string): Promise<{ success: boolean }> {
    return this.request(`/model-prices/${encodeURIComponent(modelId)}`, {
      method: "DELETE",
    });
  }

  async listUnpricedModels(): Promise<UnpricedModels> {
    return this.request("/model-prices/unpriced");
  }

  async listPriceSyncRuns(limit = 20): Promise<PriceSyncRun[]> {
    return this.request(`/price-sync/runs?limit=${limit}`);
  }

  async previewPriceSync(source: PriceSyncSource): Promise<PriceSyncPreview> {
    return this.request(`/price-sync/${encodeURIComponent(source)}/preview`, {
      method: "POST",
    });
  }

  async applyPriceSync(source: PriceSyncSource, previewId: string): Promise<PriceSyncRun> {
    return this.request(`/price-sync/${encodeURIComponent(source)}/apply`, {
      method: "POST",
      body: JSON.stringify({ preview_id: previewId }),
    });
  }

  // Model capabilities
  async listCapabilityRules(): Promise<CapabilityRuleView[]> {
    const response = await this.request<{ rules: CapabilityRuleView[] }>(
      "/model-capabilities/rules",
    );
    return response.rules;
  }

  async upsertCapabilityRule(
    id: string,
    input: UpsertCapabilityRuleInput,
  ): Promise<CapabilityRuleView> {
    return this.request(`/model-capabilities/rules/${encodeURIComponent(id)}`, {
      method: "PUT",
      body: JSON.stringify(input),
    });
  }

  async deleteCapabilityRule(id: string): Promise<void> {
    await this.request(`/model-capabilities/rules/${encodeURIComponent(id)}`, {
      method: "DELETE",
    });
  }

  async listCapabilityAliases(): Promise<ModelAliasView[]> {
    const response = await this.request<{ aliases: ModelAliasView[] }>(
      "/model-capabilities/aliases",
    );
    return response.aliases;
  }

  async upsertCapabilityAlias(
    id: string,
    input: UpsertModelAliasInput,
  ): Promise<ModelAliasView> {
    return this.request(`/model-capabilities/aliases/${encodeURIComponent(id)}`, {
      method: "PUT",
      body: JSON.stringify(input),
    });
  }

  async deleteCapabilityAlias(id: string): Promise<void> {
    await this.request(`/model-capabilities/aliases/${encodeURIComponent(id)}`, {
      method: "DELETE",
    });
  }

  async resolveCapabilities(input: ResolveCapabilitiesInput): Promise<CapabilityResolution> {
    return this.request("/model-capabilities/resolve", {
      method: "POST",
      body: JSON.stringify(input),
    });
  }

  async fetchChannelModels(input: FetchChannelModelsInput): Promise<{
    models: string[];
    compact_scheme?: "same_model" | "openai_compact_sibling";
    compact_models?: string[];
  }> {
    const body: FetchChannelModelsInput = {
      provider_type: input.provider_type,
      base_url: input.base_url,
      proxy_url: input.proxy_url,
    };
    if (input.api_key?.trim()) body.api_key = input.api_key.trim();
    if (input.provider_id?.trim()) body.provider_id = input.provider_id.trim();
    if (input.channel_id?.trim()) body.channel_id = input.channel_id.trim();

    return this.request("/fetch-channel-models", {
      method: "POST",
      body: JSON.stringify(body),
    });
  }

  async probeChannelWebsocket(
    input: ProbeChannelWebsocketInput,
  ): Promise<ProbeChannelWebsocketResult> {
    const body: ProbeChannelWebsocketInput = {
      provider_type: input.provider_type,
      base_url: input.base_url,
      proxy_url: input.proxy_url,
    };
    if (input.api_key?.trim()) body.api_key = input.api_key.trim();
    if (input.provider_id?.trim()) body.provider_id = input.provider_id.trim();
    if (input.channel_id?.trim()) body.channel_id = input.channel_id.trim();
    if (input.model?.trim()) body.model = input.model.trim();
    const headers: Record<string, string> = {
      "Content-Type": "application/json",
    };
    const response = await fetch(`${API_BASE}/probe-channel-websocket`, {
      method: "POST",
      headers,
      credentials: "include",
      body: JSON.stringify(body),
    });
    let data: {
      supported?: boolean;
      http_status?: number | null;
      warmup?: ProbeChannelWebsocketResult["warmup"];
      error?: string | null | { code?: string; message?: string; param?: string | null };
    } = {};
    try {
      data = (await response.json()) as typeof data;
    } catch {
      data = {};
    }
    const errorCode =
      typeof data.error === "object" && data.error ? data.error.code : undefined;
    const errorMessage =
      typeof data.error === "string"
        ? data.error
        : data.error && typeof data.error === "object"
          ? data.error.message
          : undefined;
    if (response.status === 401 && errorCode === "unauthorized") {
      notifyDashboardUnauthorized();
      throw new DashboardApiError(
        errorCode || "unauthorized",
        errorMessage || "unauthorized",
        typeof data.error === "object" && data.error ? (data.error.param ?? null) : null,
      );
    }
    if (
      response.ok &&
      typeof data.supported === "boolean" &&
      (data.warmup === "skipped" ||
        data.warmup === "ok" ||
        data.warmup === "protocol_error")
    ) {
      return {
        supported: data.supported,
        http_status: data.http_status ?? null,
        warmup: data.warmup,
        error: typeof data.error === "string" ? data.error : errorMessage ?? null,
      };
    }
    return {
      supported: false,
      http_status: Number.isFinite(response.status) ? response.status : null,
      warmup: "skipped",
      error: errorMessage || `HTTP ${response.status}`,
    };
  }

  private requestLogParams(filters: RequestLogsFilter) {
    const params = new URLSearchParams();
    for (const [key, value] of Object.entries(filters)) {
      if (value) params.set(key, value);
    }
    return params;
  }

  listRequestLogs(limit: number, filters: RequestLogsFilter, cursor?: string) {
    const params = this.requestLogParams(filters);
    params.set("view", "page");
    params.set("limit", String(limit));
    if (cursor) params.set("cursor", cursor);
    return this.request<RequestLogsResponse>(`/request-logs?${params}`);
  }

  requestLogSummary(filters: RequestLogsFilter) {
    const params = this.requestLogParams(filters);
    params.set("view", "summary");
    return this.request<RequestLogSummary>(`/request-logs?${params}`);
  }

  async getRequestCapture(
    requestId: string,
    userId?: string,
  ): Promise<RequestCaptureDetail> {
    const params = new URLSearchParams();
    if (userId) params.set("user_id", userId);
    const query = params.toString();
    return this.request(
      `/request-captures/${encodeURIComponent(requestId)}${query ? `?${query}` : ""}`,
    );
  }

  private personalUsageQuery(path: string, query: object) {
    const params = new URLSearchParams();
    for (const [key, value] of Object.entries(query)) {
      if (value !== undefined) params.set(key, String(value));
    }
    return `/me/usage${path}?${params}`;
  }

  getPersonalUsage(period: UsagePeriod) {
    const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
    return this.request<PersonalUsage>(this.personalUsageQuery("", { ...period, timezone }));
  }

  getUsageRequests(filters: UsageDrilldown, page: number) {
    return this.request<UsagePage>(this.personalUsageQuery("/requests", { ...filters, page }));
  }

  getRecentModelUsage(model: string, key?: string) {
    return this.request<UsageRequest[]>(this.personalUsageQuery("/recent", { model, key }));
  }

  async getDashboardPerformance(): Promise<DashboardPerformance> {
    return this.request("/performance");
  }

  async getMyLiveUsage(): Promise<UserLiveUsage> {
    return this.request("/me/live-usage");
  }

  async getAdminOverview(spendWindow = "24h"): Promise<AdminOverview> {
    const params = new URLSearchParams();
    params.set("spend_window", spendWindow);
    return this.request(`/admin/overview?${params.toString()}`);
  }

  async testChannel(
    providerId: string,
    channelId: string,
    model?: string,
    stream?: boolean,
    signal?: AbortSignal,
  ): Promise<ChannelTestResult> {
    return this.request(`/providers/${providerId}/channels/${channelId}/test`, {
      method: "POST",
      body: JSON.stringify({ model, stream }),
      signal,
    });
  }

  async listMarketplaceModels(): Promise<MarketplaceModelRecord[]> {
    return this.request("/marketplace/models");
  }

  // Recharge (recharge-system.spec.md §9)
  async listRechargeChannels(): Promise<RechargeChannel[]> {
    const response = await this.request<{ channels: RechargeChannel[] }>(
      "/recharge/channels",
    );
    return response.channels;
  }

  async createRechargeOrder(
    input: CreateRechargeOrderInput,
  ): Promise<CreateRechargeOrderResponse> {
    return this.request("/recharge/orders", {
      method: "POST",
      body: JSON.stringify(input),
    });
  }

  async listRechargeOrders(
    limit = 20,
    offset = 0,
    filters?: RechargeOrdersFilter,
  ): Promise<RechargeOrdersResponse> {
    const params = new URLSearchParams();
    params.set("limit", String(limit));
    params.set("offset", String(offset));
    if (filters?.status) params.set("status", filters.status);
    if (filters?.username) params.set("username", filters.username);
    return this.request(`/recharge/orders?${params.toString()}`);
  }

  async getRechargeOrder(orderId: string): Promise<RechargeOrder> {
    const response = await this.request<{ order: RechargeOrder }>(
      `/recharge/orders/${encodeURIComponent(orderId)}`,
    );
    return response.order;
  }

  async refundRechargeOrder(
    orderId: string,
    manual: boolean,
  ): Promise<RechargeOrder> {
    const response = await this.request<{ order: RechargeOrder }>(
      `/recharge/orders/${encodeURIComponent(orderId)}/refund`,
      {
        method: "POST",
        body: JSON.stringify({ manual }),
      },
    );
    return response.order;
  }

  async listLedger(
    limit = 20,
    offset = 0,
    kinds?: string[],
    username?: string,
  ): Promise<LedgerResponse> {
    const params = new URLSearchParams();
    params.set("limit", String(limit));
    params.set("offset", String(offset));
    if (kinds && kinds.length > 0) params.set("kinds", kinds.join(","));
    if (username) params.set("username", username);
    return this.request(`/ledger?${params.toString()}`);
  }

  // Payment channels (admin, recharge-system.spec.md §9.2)
  async listPaymentChannels(): Promise<PaymentChannel[]> {
    const response = await this.request<{ channels: PaymentChannel[] }>(
      "/payment-channels",
    );
    return response.channels;
  }

  async createPaymentChannel(
    input: CreatePaymentChannelInput,
  ): Promise<PaymentChannel> {
    const response = await this.request<{ channel: PaymentChannel }>(
      "/payment-channels",
      { method: "POST", body: JSON.stringify(input) },
    );
    return response.channel;
  }

  async updatePaymentChannel(
    id: string,
    input: UpdatePaymentChannelInput,
  ): Promise<PaymentChannel> {
    const response = await this.request<{ channel: PaymentChannel }>(
      `/payment-channels/${encodeURIComponent(id)}`,
      {
        method: "PUT",
        body: JSON.stringify(input),
      },
    );
    return response.channel;
  }

  async deletePaymentChannel(id: string): Promise<void> {
    await this.request(`/payment-channels/${encodeURIComponent(id)}`, {
      method: "DELETE",
    });
  }
}

export const api = new ApiClient();
