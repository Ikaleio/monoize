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

export const MAX_TOKENS_FIELDS: readonly MaxTokensField[] = ["max_completion_tokens", "max_tokens"];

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

export const REASONING_FLAGS = ["budget_can_disable", "rejects_forced_tool_choice_with_adaptive"] as const;
export const OUTPUT_FLAGS = ["stream_options_include_usage", "chat_reasoning_details"] as const;
export const TOOL_FLAGS = [
  "supports_explicit_cache_breakpoints",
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

export const PATCH_SECTIONS = ["reasoning", "sampling", "output", "tools", "images"] as const;
export type PatchSection = (typeof PATCH_SECTIONS)[number];

const SECTION_KEYS: Record<Exclude<PatchSection, "sampling">, readonly (keyof CapabilityPatchDraft)[]> = {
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
  tools: TOOL_FLAGS,
  images: ["image_sizes", ...IMAGE_FLAGS],
};

/** Set fields of one section. Each sampling constraint counts; effort budgets count once. */
export function patchSectionCount(draft: CapabilityPatchDraft, section: PatchSection): number {
  if (section === "sampling") {
    return Object.values(draft.sampling ?? {}).filter((value) => value !== undefined).length;
  }
  return SECTION_KEYS[section].filter((key) =>
    key === "effort_budgets" ? Object.keys(draft.effort_budgets ?? {}).length > 0 : draft[key] !== undefined,
  ).length;
}

export function patchFieldCount(draft: CapabilityPatchDraft): number {
  return PATCH_SECTIONS.reduce((sum, section) => sum + patchSectionCount(draft, section), 0);
}

/** The first empty tier when some effort budget tiers are set and others are not. */
export function missingEffortTier(draft: CapabilityPatchDraft): (typeof BUDGET_TIERS)[number] | undefined {
  const tiers = draft.effort_budgets;
  if (!tiers || Object.keys(tiers).length === 0) return undefined;
  return BUDGET_TIERS.find((tier) => tiers[tier] === undefined);
}

/** The patch to send: unset keys dropped; effort budgets only when all six tiers are set. */
export function patchFromDraft(draft: CapabilityPatchDraft): CapabilityPatch {
  const { effort_budgets, ...patch } = draft;
  const complete = effort_budgets && BUDGET_TIERS.every((tier) => effort_budgets[tier] !== undefined);
  return compactOverrides<CapabilityPatch>({
    ...patch,
    effort_budgets: complete ? (effort_budgets as ReasoningBudgetTiers) : undefined,
  });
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
export function compactOverrides<T extends { sampling?: SamplingConstraints }>(value: T): T {
  const result: Record<string, unknown> = {};
  for (const [key, entry] of Object.entries(value)) {
    if (entry === undefined) continue;
    if (key === "sampling") {
      const sampling = Object.fromEntries(
        Object.entries(entry as SamplingConstraints).filter(([, item]) => item !== undefined),
      );
      if (Object.keys(sampling).length > 0) result.sampling = sampling;
      continue;
    }
    result[key] = entry;
  }
  return result as T;
}
