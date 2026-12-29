import type {
  CapabilityPatch,
  DisabledThinkingWire,
  MaxTokensField,
  ModelVersion,
  ProviderProtocol,
  ReasoningBudgetTiers,
  ReasoningStyle,
  SamplingConstraints,
} from "./api";

export const PROVIDER_PROTOCOLS: readonly ProviderProtocol[] = [
  "urp",
  "responses",
  "chat_completion",
  "messages",
  "gemini",
  "openai_image",
  "openrouter_image",
  "replicate",
];

export const REASONING_STYLES: readonly ReasoningStyle[] = [
  "unsupported",
  "effort",
  "adaptive_effort",
  "budget",
];

export const DISABLED_THINKING_WIRES: readonly DisabledThinkingWire[] = [
  "disabled",
  "between_tools",
  "omit",
];

export const MAX_TOKENS_FIELDS: readonly MaxTokensField[] = [
  "max_completion_tokens",
  "max_tokens",
];

export const BUDGET_TIERS = [
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
] as const satisfies readonly (keyof ReasoningBudgetTiers)[];

/** A capability patch while it is edited: effort budgets are entered one tier at a time. */
export type CapabilityPatchDraft = Omit<CapabilityPatch, "effort_budgets"> & {
  effort_budgets?: Partial<ReasoningBudgetTiers>;
};

export const REASONING_FLAGS = [
  "budget_can_disable",
  "rejects_forced_tool_choice_with_adaptive",
] as const;
export const OUTPUT_FLAGS = [
  "stream_options_include_usage",
  "chat_reasoning_details",
] as const;
export const TOOL_FLAGS = [
  "supports_explicit_cache_breakpoints",
  "supports_tool_search",
  "supports_priority",
  "requires_call_signatures",
  "supports_media_resolution",
] as const;
export const IMAGE_FLAGS = [
  "image_output",
  "extended_image_ratios",
  "responses_image_tool_model_passthrough",
] as const;

export type CapabilityFlag =
  | (typeof REASONING_FLAGS)[number]
  | (typeof OUTPUT_FLAGS)[number]
  | (typeof TOOL_FLAGS)[number]
  | (typeof IMAGE_FLAGS)[number];

export const CHAT_PATH_FIELDS = [
  "chat_reasoning_path",
  "chat_reasoning_summary_path",
  "chat_encrypted_reasoning_path",
  "chat_tool_call_signature_path",
] as const satisfies readonly (keyof CapabilityPatch)[];

export const WIRE_QUIRK_FLAGS = [
  "merge_consecutive_roles",
  "strip_orphaned_tool_calls",
  "force_upstream_stream",
  "extract_markdown_images",
] as const;
export const WIRE_QUIRK_FIELDS = [
  "system_role_wire",
  ...WIRE_QUIRK_FLAGS,
  "append_empty_user",
  "chat_think_xml_tag",
  "chat_think_xml_encode",
  "custom_tools_lowering",
  "tool_name_aliases",
  "effort_model_suffixes",
] as const;

export const PATCH_SECTIONS = [
  "reasoning",
  "sampling",
  "output",
  "chatPaths",
  "tools",
  "images",
  "wireQuirks",
] as const;
export type PatchSection = (typeof PATCH_SECTIONS)[number];

const SECTION_KEYS: Record<
  Exclude<PatchSection, "sampling">,
  readonly (keyof CapabilityPatchDraft)[]
> = {
  reasoning: [
    "reasoning_style",
    "supported_efforts",
    "disabled_thinking_wire",
    "budget_min",
    "budget_max",
    "effort_budgets",
    ...REASONING_FLAGS,
  ],
  output: ["default_max_tokens", "max_tokens_field", ...OUTPUT_FLAGS],
  chatPaths: [...CHAT_PATH_FIELDS, "chat_reasoning_summary_request"],
  tools: TOOL_FLAGS,
  wireQuirks: WIRE_QUIRK_FIELDS,
  images: ["image_sizes", "responses_default_image_tool_model", ...IMAGE_FLAGS],
};

/** Set fields of one section. Each sampling constraint counts; effort budgets count once. */
export function patchSectionCount(
  draft: CapabilityPatchDraft,
  section: PatchSection,
): number {
  if (section === "sampling") {
    return Object.values(draft.sampling ?? {}).filter(
      (value) => value !== undefined,
    ).length;
  }
  return SECTION_KEYS[section].filter((key) =>
    key === "effort_budgets"
      ? Object.keys(draft.effort_budgets ?? {}).length > 0
      : draft[key] !== undefined,
  ).length;
}

export function patchFieldCount(draft: CapabilityPatchDraft): number {
  return PATCH_SECTIONS.reduce(
    (sum, section) => sum + patchSectionCount(draft, section),
    0,
  );
}

/** The first empty tier when some effort budget tiers are set and others are not. */
export function missingEffortTier(
  draft: CapabilityPatchDraft,
): (typeof BUDGET_TIERS)[number] | undefined {
  const tiers = draft.effort_budgets;
  if (!tiers || Object.keys(tiers).length === 0) return undefined;
  return BUDGET_TIERS.find((tier) => tiers[tier] === undefined);
}

/** The patch to send: unset keys dropped; effort budgets only when all six tiers are set. */
export function patchFromDraft(draft: CapabilityPatchDraft): CapabilityPatch {
  const { effort_budgets, ...patch } = draft;
  const complete =
    effort_budgets &&
    BUDGET_TIERS.every((tier) => effort_budgets[tier] !== undefined);
  return compactOverrides<CapabilityPatch>({
    ...patch,
    effort_budgets: complete
      ? (effort_budgets as ReasoningBudgetTiers)
      : undefined,
  });
}

/** A Chat wire path as the server requires: 1 to 8 dot-separated keys of letters, digits, `_` or `-`. */
export const CHAT_PATH_PATTERN = /^[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+){0,7}$/;

export const SUMMARY_REQUEST_MAX_BYTES = 4096;
const SUMMARY_REQUEST_RESERVED_KEYS = [
  "model",
  "messages",
  "stream",
  "tools",
] as const;

export type SummaryRequestParse =
  | { value: Record<string, unknown> }
  | { error: "json" | "object" | "size" }
  | { error: "reserved"; key: (typeof SUMMARY_REQUEST_RESERVED_KEYS)[number] };

/**
 * Parses `chat_reasoning_summary_request` text with the server's rules: a JSON object of at
 * most 4096 bytes as compact JSON that sets none of the reserved top-level keys.
 */
export function parseSummaryRequest(text: string): SummaryRequestParse {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return { error: "json" };
  }
  if (typeof value !== "object" || value === null || Array.isArray(value))
    return { error: "object" };
  const key = SUMMARY_REQUEST_RESERVED_KEYS.find((reserved) =>
    Object.hasOwn(value, reserved),
  );
  if (key) return { error: "reserved", key };
  if (
    new TextEncoder().encode(JSON.stringify(value)).byteLength >
    SUMMARY_REQUEST_MAX_BYTES
  ) {
    return { error: "size" };
  }
  return { value: value as Record<string, unknown> };
}

/** `[4, 6]` → `4.6`; absent → empty string. */
export function formatVersion(version: ModelVersion | undefined): string {
  return version ? `${version[0]}.${version[1]}` : "";
}

/** `4.6` → `[4, 6]`, `5` → `[5, 0]`; empty → undefined; anything else → null. */
export function parseVersion(text: string): ModelVersion | undefined | null {
  const trimmed = text.trim();
  if (!trimmed) return undefined;
  const match = /^(\d+)(?:\.(\d+))?$/.exec(trimmed);
  return match ? [Number(match[1]), Number(match[2] ?? 0)] : null;
}

/**
 * Drops unset keys, so only explicit overrides reach the server. An empty `sampling`
 * object counts as unset.
 */
export function compactOverrides<T extends { sampling?: SamplingConstraints }>(
  value: T,
): T {
  const result: Record<string, unknown> = {};
  for (const [key, entry] of Object.entries(value)) {
    if (entry === undefined) continue;
    if (key === "sampling") {
      const sampling = Object.fromEntries(
        Object.entries(entry as SamplingConstraints).filter(
          ([, item]) => item !== undefined,
        ),
      );
      if (Object.keys(sampling).length > 0) result.sampling = sampling;
      continue;
    }
    result[key] = entry;
  }
  return result as T;
}
