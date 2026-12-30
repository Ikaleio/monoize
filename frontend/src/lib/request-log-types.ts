/** Request-log rows and list queries of the dashboard API. */

/** How the serving attempt sent its input upstream. */
export interface UpstreamDispatch {
  transport: "http" | "websocket";
  /** `delta` continued from a parent; `replayed` resent the full input after the upstream lost it. */
  input: "full" | "delta" | "replayed";
  /** Leading input items that the parent response covers. */
  reused_items: number;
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
  ttft_ms?: number | string | null;
  first_token_ms?: number | string | null;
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
  /** Admin-only: how the serving attempt sent its input to a Responses upstream. */
  upstream_dispatch?: UpstreamDispatch;
  /** Admin-only: the upstream sent the whole text of the stream in one go. */
  arrived_at_once?: boolean;
  provider: RequestLogProvider;
  channel: RequestLogChannel;
  affinity?: RequestLogAffinity;
  user: RequestLogUser;
  api_key: RequestLogApiKey;
  tokens: RequestLogTokens;
  timing: RequestLogTiming;
  billing: RequestLogBilling;
  /** With `requested_model`, the name before a redirect, only when one applied. */
  usage?: Record<string, unknown>;
  error: RequestLogError;
  has_capture?: boolean;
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
