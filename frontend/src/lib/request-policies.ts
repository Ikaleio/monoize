import type { ChatDialect } from "./api";

export interface ImageCompressConfig {
  max_edge_px?: number | null;
  default_format?:
    | "original"
    | "jpg"
    | "jpegxl_lossless"
    | "jpegxl"
    | "webp_lossless"
    | "webp"
    | "png";
  alpha_format?:
    Exclude<ImageCompressConfig["default_format"], "jpg"> | "auto" | "skip";
  jpeg_quality?: number;
  jpegxl_quality?: number;
  jpegxl_effort?: number;
  webp_quality?: number;
  skip_if_smaller?: boolean;
}

export interface UrlResolveConfig {
  timeout_seconds?: number;
  max_bytes?: number;
  roles?: string[] | null;
}

export type ScopedMediaRule<T> = T & { enabled: boolean; models?: string[] };

interface MediaSettings {
  compress_input: ImageCompressConfig;
  compress_output: ImageCompressConfig;
  resolve_input_urls: UrlResolveConfig;
  resolve_output_urls: UrlResolveConfig;
}

export interface ScopedMediaOverride extends Partial<MediaSettings> {
  enabled: boolean;
  models: string[];
}

export type MediaPolicy = {
  [K in keyof MediaSettings]?: ScopedMediaRule<MediaSettings[K]>;
} & {
  model_overrides?: ScopedMediaOverride[];
};

export type DownstreamChatReasoningWire =
  "standard" | "reasoning_content" | "summary_only" | "think_xml";

/** What a request is for, where the client says so. */
export type RequestKind = "auxiliary" | "subagent" | "compaction" | "title";

export interface ModelRedirectRule {
  pattern: string;
  replace: string;
  /** Limits the rule to one kind of request. Any request matches without it. */
  request_kind?: RequestKind;
}

export interface DownstreamWireFlatOptions {
  sse_max_frame_length?: number;
  strip_encrypted_reasoning?: boolean;
  chat_reasoning_wire?: DownstreamChatReasoningWire;
  chat_think_xml_tag?: string;
  responses_content_to_summary?: boolean;
  responses_search_links?: boolean;
  assistant_images_to_markdown?: boolean;
  extract_markdown_images?: boolean;
  assistant_image_markdown_template?: string;
}

export interface ScopedDownstreamWireOverride extends DownstreamWireFlatOptions {
  enabled: boolean;
  models: string[];
}

export interface DownstreamWireOptions extends DownstreamWireFlatOptions {
  model_overrides?: ScopedDownstreamWireOverride[];
}

export type SystemRoleWire = "system" | "developer";
export interface EffortModelSuffixRule {
  pattern: string;
  suffix: string;
}
export interface CustomToolsLowering {
  names?: string[];
}

export type ProviderProtocol =
  | "urp"
  | "responses"
  | "chat_completion"
  | "messages"
  | "gemini"
  | "openai_image"
  | "openrouter_image"
  | "replicate";
export type ProviderType =
  ProviderProtocol | "system_one" | "openai_decisions" | "openrouter_decisions";
export type ReasoningEffort =
  | "none"
  | "minimal"
  | "low"
  | "medium"
  | "high"
  | "xhigh"
  | "max"
  | (string & {});
export type ReasoningStyle =
  "unsupported" | "effort" | "adaptive_effort" | "budget";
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
  system_role_wire?: SystemRoleWire;
  merge_consecutive_roles?: boolean;
  append_empty_user?: string;
  strip_orphaned_tool_calls?: boolean;
  force_upstream_stream?: boolean;
  chat_think_xml_tag?: string;
  chat_think_xml_encode?: boolean;
  extract_markdown_images?: boolean;
  custom_tools_lowering?: CustomToolsLowering;
  tool_name_aliases?: Record<string, string>;
  effort_model_suffixes?: EffortModelSuffixRule[];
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
  supports_tool_search?: boolean;
  supports_priority?: boolean;
  requires_call_signatures?: boolean;
  supports_media_resolution?: boolean;
  image_output?: boolean;
  image_sizes?: string[];
  extended_image_ratios?: boolean;
  responses_image_tool_model_passthrough?: boolean;
  responses_default_image_tool_model?: string;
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

export interface ScopedCapabilityOverride extends CapabilityPatch {
  enabled: boolean;
  models?: string[];
}

export interface RequestPolicies {
  media_policy: MediaPolicy;
  downstream_wire: DownstreamWireOptions;
  capability_overrides: ScopedCapabilityOverride[];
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

export interface ResolvedModelCapabilities extends CapabilityPatch {
  merge_consecutive_roles: boolean;
  strip_orphaned_tool_calls: boolean;
  extract_markdown_images: boolean;
  chat_think_xml_encode: boolean;
  reasoning_style: ReasoningStyle;
  supported_efforts: ReasoningEffort[];
  disabled_thinking_wire: DisabledThinkingWire;
  budget_can_disable: boolean;
  sampling: SamplingConstraints;
  rejects_forced_tool_choice_with_adaptive: boolean;
  supports_explicit_cache_breakpoints: boolean;
  supports_tool_search: boolean;
  supports_priority: boolean;
  requires_call_signatures: boolean;
  supports_media_resolution: boolean;
  image_output: boolean;
  image_sizes: string[];
  extended_image_ratios: boolean;
  responses_image_tool_model_passthrough: boolean;
  stream_options_include_usage: boolean;
  max_tokens_field: MaxTokensField;
  chat_reasoning_details: boolean;
}

/** Leave absent options out of drafts as well as the JSON sent to the server. */
export function setOption<T, K extends keyof T>(
  settings: T,
  key: K,
  value: T[K],
): T {
  const next = { ...settings };
  if (value === undefined) delete next[key];
  else next[key] = value;
  return next;
}

export function policyCounts({
  media_policy,
  downstream_wire,
  capability_overrides,
}: RequestPolicies) {
  const { model_overrides: mediaRules = [], ...media } = media_policy;
  const { model_overrides: wireRules = [], ...wire } = downstream_wire;
  return {
    media:
      Object.values(media).filter((rule) => rule.enabled).length +
      mediaRules.filter((rule) => rule.enabled).length,
    wire:
      Object.keys(wire).length +
      wireRules.filter((rule) => rule.enabled).length,
    capabilities: capability_overrides.filter((rule) => rule.enabled).length,
  };
}

/** Do not overwrite a concurrently edited policy when changing unrelated key settings. */
export function policyChanges(
  next: RequestPolicies,
  previous?: RequestPolicies,
): Partial<RequestPolicies> {
  if (!previous) return next;
  const changes: Partial<RequestPolicies> = {};
  if (next.media_policy !== previous.media_policy)
    changes.media_policy = next.media_policy;
  if (next.downstream_wire !== previous.downstream_wire)
    changes.downstream_wire = next.downstream_wire;
  if (next.capability_overrides !== previous.capability_overrides)
    changes.capability_overrides = next.capability_overrides;
  return changes;
}
