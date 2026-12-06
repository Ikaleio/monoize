import type {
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
