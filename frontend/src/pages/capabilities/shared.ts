import type {
  CapabilityPatch,
  CapabilityRuleView,
  DialectCapabilitiesOverride,
  ModelAliasView,
  ModelCapabilityRule,
} from "@/lib/api";

/** Strings render verbatim; arrays, objects, numbers and booleans as JSON. */
export function formatCapabilityValue(value: unknown): string {
  return typeof value === "string" ? value : JSON.stringify(value);
}

/** `key=value` for every key a rule patch or channel override sets, in declaration order. */
export function patchSummary(patch: CapabilityPatch | DialectCapabilitiesOverride): string[] {
  return Object.entries(patch)
    .filter(([, value]) => value !== undefined)
    .map(([key, value]) => `${key}=${formatCapabilityValue(value)}`);
}

export type RuleEditorTarget =
  | { mode: "create"; template: ModelCapabilityRule | null }
  | { mode: "edit"; rule: CapabilityRuleView };

export type AliasEditorTarget = { mode: "create" } | { mode: "edit"; alias: ModelAliasView };
