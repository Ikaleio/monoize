import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight, FlaskConical } from "lucide-react";
import { CapabilityField, CapabilityPatchFields } from "@/components/capabilities/capability-fields";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { EmptyState } from "@/components/ui/empty-state";
import { Input } from "@/components/ui/input";
import { QueryError } from "@/components/ui/query-error";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import type { ChatDialect, ProviderProtocol, ResolveCapabilitiesInput, ResolvedModelCapabilities } from "@/lib/api";
import {
  BUDGET_TIERS,
  CHAT_PATH_FIELDS,
  PROVIDER_PROTOCOLS,
  formatVersion,
  missingEffortTier,
  patchFieldCount,
  patchFromDraft,
  type CapabilityPatchDraft,
} from "@/lib/capabilities";
import { useCapabilityResolution, useCapabilityRules } from "@/lib/swr";
import { CHAT_DIALECTS, PROVIDER_TYPE_CONFIG } from "@/pages/providers/shared";
import { MatcherSummary, OriginBadge } from "./rule-badges";
import { formatCapabilityValue, patchSummary } from "./shared";

const DEBOUNCE_MS = 300;

const CAPABILITY_KEYS = [
  "reasoning_style",
  "supported_efforts",
  "disabled_thinking_wire",
  "budget_min",
  "budget_max",
  "budget_can_disable",
  "effort_budgets",
  "rejects_forced_tool_choice_with_adaptive",
  "sampling",
  "default_max_tokens",
  "max_tokens_field",
  "stream_options_include_usage",
  "chat_reasoning_details",
  ...CHAT_PATH_FIELDS,
  "chat_reasoning_summary_request",
  "supports_explicit_cache_breakpoints",
  "requires_call_signatures",
  "supports_media_resolution",
  "image_output",
  "image_sizes",
  "extended_image_ratios",
  "responses_image_tool_model_passthrough",
] as const satisfies readonly (keyof ResolvedModelCapabilities)[];

// Unset, these keep the Chat dialect's built-in handling.
const CHAT_WIRE_KEYS: ReadonlySet<string> = new Set([...CHAT_PATH_FIELDS, "chat_reasoning_summary_request"]);

interface ResolverDraft {
  model: string;
  protocol: ProviderProtocol;
  chatDialect: ChatDialect;
  overrides: CapabilityPatchDraft;
}

const NO_OVERRIDES: CapabilityPatchDraft = {};

function ResultSkeleton() {
  return (
    <div className="grid gap-4 lg:grid-cols-2" aria-hidden="true">
      {[0, 1].map((card) => (
        <Card key={card}>
          <CardHeader>
            <Skeleton className="h-5 w-40" />
          </CardHeader>
          <CardContent className="space-y-3">
            {[0, 1, 2, 3].map((row) => (
              <Skeleton key={row} className="h-5 w-full" />
            ))}
          </CardContent>
        </Card>
      ))}
    </div>
  );
}

function DefinitionRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1 border-b py-2 last:border-0 sm:flex-row sm:items-baseline sm:justify-between sm:gap-4">
      <dt className="shrink-0 text-muted-foreground">{label}</dt>
      <dd className="min-w-0 break-all sm:text-end">{children}</dd>
    </div>
  );
}

/** Live test of how the current catalog resolves a model name. */
export function ResolverTestTab() {
  const { t } = useTranslation();
  const [draft, setDraft] = useState<ResolverDraft>({
    model: "",
    protocol: "messages",
    chatDialect: "generic",
    overrides: {},
  });
  const [submittedKey, setSubmittedKey] = useState("");

  const draftKey = useMemo(() => {
    const model = draft.model.trim();
    if (!model) return "";
    const overrides = patchFromDraft(draft.overrides);
    const input: ResolveCapabilitiesInput = {
      model,
      protocol: draft.protocol,
      ...(draft.protocol === "chat_completion" ? { chat_dialect: draft.chatDialect } : {}),
      ...(Object.keys(overrides).length > 0 ? { channel_overrides: overrides } : {}),
    };
    return JSON.stringify(input);
  }, [draft]);

  useEffect(() => {
    const handle = window.setTimeout(() => setSubmittedKey(draftKey), DEBOUNCE_MS);
    return () => window.clearTimeout(handle);
  }, [draftKey]);

  const submitted = useMemo(
    () => (submittedKey ? (JSON.parse(submittedKey) as ResolveCapabilitiesInput) : null),
    [submittedKey],
  );
  const { data, error, isLoading, isValidating, mutate } = useCapabilityResolution(submitted);
  const { data: rules } = useCapabilityRules();
  const rulesById = useMemo(() => new Map((rules ?? []).map((rule) => [rule.id, rule])), [rules]);

  const renderValue = (key: (typeof CAPABILITY_KEYS)[number], capabilities: ResolvedModelCapabilities) => {
    const value = capabilities[key];
    if (value === undefined) {
      return (
        <span className="text-muted-foreground">
          {key === "effort_budgets"
            ? t("capabilities.resolver.globalTiers")
            : CHAT_WIRE_KEYS.has(key)
              ? t("capabilities.resolver.dialectDefault")
              : "—"}
        </span>
      );
    }
    if (typeof value === "boolean") return t(value ? "settings.valueOn" : "settings.valueOff");
    if (key === "reasoning_style") return t(`capabilities.reasoningStyles.${value as string}`);
    if (key === "effort_budgets") {
      const tiers = capabilities.effort_budgets!;
      return <span className="font-mono">{BUDGET_TIERS.map((tier) => `${tier} ${tiers[tier]}`).join(" · ")}</span>;
    }
    if (key === "sampling") {
      const constraints = Object.entries(capabilities.sampling).filter(([, item]) => item !== undefined);
      return constraints.length > 0 ? (
        <span className="font-mono">
          {constraints.map(([name, item]) => `${name}=${formatCapabilityValue(item)}`).join(", ")}
        </span>
      ) : (
        <span className="text-muted-foreground">{t("capabilities.resolver.noConstraints")}</span>
      );
    }
    if (Array.isArray(value)) {
      return value.length > 0 ? (
        <span className="font-mono">{value.join(", ")}</span>
      ) : (
        <span className="text-muted-foreground">—</span>
      );
    }
    return <span className="font-mono">{formatCapabilityValue(value)}</span>;
  };

  const overrideEntries = submitted?.channel_overrides ? patchSummary(submitted.channel_overrides) : [];
  const draftOverrideCount = patchFieldCount(draft.overrides);

  return (
    <div className="space-y-6">
      <Card>
        <CardHeader>
          <CardTitle>{t("capabilities.resolver.inputTitle")}</CardTitle>
          <CardDescription>{t("capabilities.resolver.inputDescription")}</CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)_minmax(0,1fr)]">
            <CapabilityField id="resolver-model" label={t("capabilities.resolver.model")}>
              <Input
                id="resolver-model"
                value={draft.model}
                placeholder="anthropic/claude-opus-5-5-20260601"
                className="font-mono"
                autoComplete="off"
                spellCheck={false}
                onChange={(event) => setDraft((previous) => ({ ...previous, model: event.target.value }))}
              />
            </CapabilityField>
            <CapabilityField id="resolver-protocol" label={t("capabilities.editor.protocol")}>
              <Select
                value={draft.protocol}
                onValueChange={(protocol) =>
                  setDraft((previous) => ({ ...previous, protocol: protocol as ProviderProtocol }))
                }
              >
                <SelectTrigger id="resolver-protocol">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectGroup>
                    {PROVIDER_PROTOCOLS.map((protocol) => (
                      <SelectItem key={protocol} value={protocol}>
                        {PROVIDER_TYPE_CONFIG[protocol].label}
                      </SelectItem>
                    ))}
                  </SelectGroup>
                </SelectContent>
              </Select>
            </CapabilityField>
            {draft.protocol === "chat_completion" ? (
              <CapabilityField id="resolver-dialect" label={t("providers.chatDialect")}>
                <Select
                  value={draft.chatDialect}
                  onValueChange={(chatDialect) =>
                    setDraft((previous) => ({ ...previous, chatDialect: chatDialect as ChatDialect }))
                  }
                >
                  <SelectTrigger id="resolver-dialect">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectGroup>
                      {CHAT_DIALECTS.map((dialect) => (
                        <SelectItem key={dialect} value={dialect}>
                          {t(`providers.chatDialects.${dialect}`)}
                        </SelectItem>
                      ))}
                    </SelectGroup>
                  </SelectContent>
                </Select>
              </CapabilityField>
            ) : null}
          </div>
          <details className="group rounded-lg border">
            <summary className="flex cursor-pointer list-none items-center justify-between gap-3 p-3">
              <span className="min-w-0 text-sm font-medium">{t("capabilities.resolver.overridesTitle")}</span>
              <span className="flex shrink-0 items-center gap-2 whitespace-nowrap text-sm text-muted-foreground">
                {draftOverrideCount > 0
                  ? t("capabilities.editor.setCount", { count: draftOverrideCount })
                  : t("capabilities.editor.noneSet")}
                <ChevronRight className="size-4 transition-transform group-open:rotate-90" aria-hidden="true" />
              </span>
            </summary>
            <div className="flex flex-col gap-3 border-t p-3">
              <p className="text-xs text-muted-foreground">{t("capabilities.resolver.overridesHint")}</p>
              <CapabilityPatchFields
                idPrefix="resolver-override"
                value={draft.overrides}
                initialValue={NO_OVERRIDES}
                showChatPaths={draft.protocol === "chat_completion"}
                onChange={(overrides) => setDraft((previous) => ({ ...previous, overrides }))}
                effortBudgetsError={
                  missingEffortTier(draft.overrides) ? t("capabilities.rules.errorEffortBudgets") : undefined
                }
              />
            </div>
          </details>
        </CardContent>
      </Card>

      {error ? <QueryError onRetry={() => mutate()} retrying={isValidating} stale={data !== undefined} /> : null}

      {!submitted ? (
        <EmptyState
          icon={<FlaskConical className="size-10" aria-hidden="true" />}
          title={t("capabilities.resolver.emptyTitle")}
          description={t("capabilities.resolver.emptyDescription")}
        />
      ) : data === undefined ? (
        isLoading ? <ResultSkeleton /> : null
      ) : (
        <div className="grid gap-4 lg:grid-cols-2" aria-busy={isValidating} aria-live="polite">
          <div className="flex min-w-0 flex-col gap-4">
            <Card>
              <CardHeader>
                <CardTitle>{t("capabilities.resolver.parsedTitle")}</CardTitle>
              </CardHeader>
              <CardContent>
                <dl className="text-sm">
                  <DefinitionRow label={t("capabilities.resolver.raw")}>
                    <span className="font-mono">{data.parsed.raw}</span>
                  </DefinitionRow>
                  <DefinitionRow label={t("capabilities.resolver.canonical")}>
                    <span className="font-mono">{data.parsed.canonical}</span>
                  </DefinitionRow>
                  <DefinitionRow label={t("capabilities.editor.family")}>
                    <span className="font-mono">{data.parsed.family}</span>
                  </DefinitionRow>
                  <DefinitionRow label={t("capabilities.resolver.version")}>
                    {data.parsed.version ? (
                      <span className="font-mono">{formatVersion(data.parsed.version)}</span>
                    ) : (
                      <span className="text-muted-foreground">{t("capabilities.resolver.noVersion")}</span>
                    )}
                  </DefinitionRow>
                  <DefinitionRow label={t("capabilities.resolver.tags")}>
                    {data.parsed.tags.length > 0 ? (
                      <span className="inline-flex flex-wrap justify-end gap-1">
                        {data.parsed.tags.map((tag) => (
                          <Badge key={tag} variant="outline" className="font-mono">
                            {tag}
                          </Badge>
                        ))}
                      </span>
                    ) : (
                      <span className="text-muted-foreground">—</span>
                    )}
                  </DefinitionRow>
                </dl>
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <CardTitle>{t("capabilities.resolver.layersTitle")}</CardTitle>
                <CardDescription>{t("capabilities.resolver.layersDescription")}</CardDescription>
              </CardHeader>
              <CardContent>
                <ol className="flex flex-col gap-3 text-sm">
                  <li className="flex gap-3">
                    <span className="w-5 shrink-0 text-end tabular-nums text-muted-foreground">1</span>
                    <div className="min-w-0">
                      <p className="font-medium">{t("capabilities.resolver.baseline")}</p>
                      <p className="text-muted-foreground">
                        {PROVIDER_TYPE_CONFIG[submitted.protocol].label}
                        {submitted.chat_dialect ? ` · ${t(`providers.chatDialects.${submitted.chat_dialect}`)}` : null}
                      </p>
                    </div>
                  </li>
                  {data.matched_rule_ids.map((ruleId, index) => {
                    const rule = rulesById.get(ruleId);
                    const patch = rule ? patchSummary(rule.patch) : [];
                    return (
                      <li key={ruleId} className="flex gap-3">
                        <span className="w-5 shrink-0 text-end tabular-nums text-muted-foreground">{index + 2}</span>
                        <div className="flex min-w-0 flex-col gap-1">
                          <p className="flex flex-wrap items-center gap-2">
                            <span className="break-all font-mono font-medium">{ruleId}</span>
                            {rule ? <OriginBadge origin={rule.origin} /> : null}
                            {rule ? (
                              <span className="tabular-nums text-muted-foreground">
                                {t("capabilities.resolver.priorityValue", { priority: rule.priority })}
                              </span>
                            ) : null}
                          </p>
                          {rule ? <MatcherSummary matcher={rule.matcher} /> : null}
                          {patch.length > 0 ? (
                            <p className="break-all font-mono text-muted-foreground">{patch.join(", ")}</p>
                          ) : null}
                        </div>
                      </li>
                    );
                  })}
                  {overrideEntries.length > 0 ? (
                    <li className="flex gap-3">
                      <span className="w-5 shrink-0 text-end tabular-nums text-muted-foreground">
                        {data.matched_rule_ids.length + 2}
                      </span>
                      <div className="flex min-w-0 flex-col gap-1">
                        <p className="font-medium">{t("capabilities.resolver.channelLayer")}</p>
                        <p className="break-all font-mono text-muted-foreground">{overrideEntries.join(", ")}</p>
                      </div>
                    </li>
                  ) : null}
                </ol>
                {data.matched_rule_ids.length === 0 ? (
                  <p className="mt-3 text-sm text-muted-foreground">{t("capabilities.resolver.noRules")}</p>
                ) : null}
              </CardContent>
            </Card>
          </div>

          <Card>
            <CardHeader>
              <CardTitle>{t("capabilities.resolver.capabilitiesTitle")}</CardTitle>
            </CardHeader>
            <CardContent>
              <dl className="text-sm">
                {CAPABILITY_KEYS.map((key) => (
                  <DefinitionRow key={key} label={t(`capabilities.fields.${key}`)}>
                    {renderValue(key, data.capabilities)}
                  </DefinitionRow>
                ))}
              </dl>
            </CardContent>
          </Card>
        </div>
      )}
    </div>
  );
}
