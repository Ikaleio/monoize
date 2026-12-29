import type { ModelRedirectRule, TransformRuleConfig } from "./api";
import type { RequestPolicies } from "./request-policies";
import type { ResponsesWsMode } from "./responses-policy";

export type RequestCaptureMode = "off" | "on";

/** How long abnormal requests of a key stay recorded. Normal ones stay for one hour at most. */
export type RequestCaptureRetention = "5m" | "1h" | "24h" | "7d";

/** Group routing strategy for an API key. */
export type ApiKeyGroupRoutingMode = "auto" | "lowest_price" | "custom";

export interface ApiKey extends RequestPolicies {
  id: string;
  name: string;
  key_prefix: string;
  key: string;
  /** The environment variable that holds the key. `key` and `key_prefix` are empty then. */
  key_env?: string;
  created_at: string;
  expires_at?: string | null;
  last_used_at?: string;
  enabled: boolean;
  sub_account_enabled: boolean;
  sub_account_balance_nano_usd: string;
  sub_account_balance_usd: string;
  model_limits: string[];
  ip_whitelist: string[];
  group_routing_mode: ApiKeyGroupRoutingMode;
  group_ids: string[];
  max_multiplier?: string | null;
  transforms: TransformRuleConfig[];
  model_redirects: ModelRedirectRule[];
  reasoning_envelope_enabled: boolean;
  request_capture_mode: RequestCaptureMode;
  request_capture_retention: RequestCaptureRetention;
  responses_ws_mode: ResponsesWsMode;
}

export type ApiKeyCreated = ApiKey;

export interface CreateApiKeyInput extends Partial<RequestPolicies> {
  name: string;
  expires_in_days?: number;
  sub_account_enabled?: boolean;
  sub_account_balance_nano_usd?: string;
  model_limits?: string[];
  ip_whitelist?: string[];
  group_routing_mode?: ApiKeyGroupRoutingMode;
  group_ids?: string[];
  max_multiplier?: string;
  transforms?: TransformRuleConfig[];
  model_redirects?: ModelRedirectRule[];
  reasoning_envelope_enabled?: boolean;
  request_capture_mode?: RequestCaptureMode;
  request_capture_retention?: RequestCaptureRetention;
  responses_ws_mode?: ResponsesWsMode;
}

export interface UpdateApiKeyInput extends Partial<RequestPolicies> {
  name?: string;
  enabled?: boolean;
  sub_account_enabled?: boolean;
  sub_account_balance_nano_usd?: string;
  expected_sub_account_balance_nano_usd?: string;
  model_limits?: string[];
  ip_whitelist?: string[];
  group_routing_mode?: ApiKeyGroupRoutingMode;
  group_ids?: string[];
  max_multiplier?: string | null;
  transforms?: TransformRuleConfig[];
  /** `null` clears the expiry (TM-UPD-0). */
  expires_at?: string | null;
  model_redirects?: ModelRedirectRule[];
  reasoning_envelope_enabled?: boolean;
  request_capture_mode?: RequestCaptureMode;
  request_capture_retention?: RequestCaptureRetention;
  responses_ws_mode?: ResponsesWsMode;
}
