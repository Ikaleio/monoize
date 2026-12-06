import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { CapabilityField } from "@/components/capabilities/capability-fields";
import { SettingsSaveBar } from "@/components/settings/settings-save-bar";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { FieldError } from "@/components/ui/field";
import { Label } from "@/components/ui/label";
import { ListField } from "@/components/ui/list-field";
import { NumberField } from "@/components/ui/number-field";
import { QueryError } from "@/components/ui/query-error";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { useUnsavedChangesGuard } from "@/hooks/use-unsaved-changes-guard";
import type {
  ProtocolToolRuleSet,
  ProtocolToolRules,
  ReasoningBudgetTiers,
  SystemSettings,
} from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { BUDGET_TIERS } from "@/lib/capabilities";
import { patchSettingsOptimistic, useSettings } from "@/lib/swr";
import { PROVIDER_TYPE_CONFIG } from "@/pages/providers/shared";

const TOOL_PROTOCOLS = ["responses", "messages", "chat_completion", "gemini"] as const satisfies readonly (keyof ProtocolToolRules)[];

interface PoliciesDraft {
  monoize_protocol_tool_rules: ProtocolToolRules;
  monoize_reasoning_budget_tiers: ReasoningBudgetTiers;
  monoize_billing_sensitive_fields: string[];
}

function draftFromSettings(settings: SystemSettings): PoliciesDraft {
  return {
    monoize_protocol_tool_rules: settings.monoize_protocol_tool_rules,
    monoize_reasoning_budget_tiers: settings.monoize_reasoning_budget_tiers,
    monoize_billing_sensitive_fields: settings.monoize_billing_sensitive_fields,
  };
}

function PoliciesSkeleton() {
  return (
    <div className="space-y-6" aria-hidden="true">
      {[0, 1, 2].map((card) => (
        <Card key={card}>
          <CardHeader className="space-y-2">
            <Skeleton className="h-5 w-48" />
            <Skeleton className="h-4 w-80 max-w-full" />
          </CardHeader>
          <CardContent className="grid gap-4 md:grid-cols-2">
            {[0, 1].map((field) => (
              <div key={field} className="space-y-2">
                <Skeleton className="h-4 w-24" />
                <Skeleton className="h-9 w-full" />
              </div>
            ))}
          </CardContent>
        </Card>
      ))}
    </div>
  );
}

/**
 * Builtin server-tool tables, effort budget tiers, and billing-sensitive fields: three
 * system settings saved together through the settings endpoint.
 */
export function ProtocolPoliciesTab({ onDirtyChange }: { onDirtyChange: (dirty: boolean) => void }) {
  const { t } = useTranslation();
  const { data: settings, error, isLoading, isValidating, mutate } = useSettings();
  // `null` until the first edit, so the server value shows through without a sync effect.
  const [draft, setDraft] = useState<PoliciesDraft | null>(null);
  const [saving, setSaving] = useState(false);
  const [tierError, setTierError] = useState<string | null>(null);
  // Remounting the fields on discard and save drops invalid NumberField text.
  const [generation, setGeneration] = useState(0);
  const invalidNumbers = useRef<Set<string>>(new Set());

  const server = settings ? draftFromSettings(settings) : null;
  const current = draft ?? server;
  const dirty = draft !== null && server !== null && JSON.stringify(draft) !== JSON.stringify(server);
  const leaveGuard = useUnsavedChangesGuard(dirty);

  useEffect(() => onDirtyChange(dirty), [dirty, onDirtyChange]);

  if (!current || !server) {
    return isLoading ? (
      <PoliciesSkeleton />
    ) : (
      <QueryError onRetry={() => mutate()} retrying={isValidating} />
    );
  }

  const update = (patch: Partial<PoliciesDraft>) => setDraft({ ...current, ...patch });
  const updateToolRules = (protocol: keyof ProtocolToolRules, patch: Partial<ProtocolToolRuleSet>) =>
    update({
      monoize_protocol_tool_rules: {
        ...current.monoize_protocol_tool_rules,
        [protocol]: { ...current.monoize_protocol_tool_rules[protocol], ...patch },
      },
    });
  const validity = (fieldId: string) => (valid: boolean) => {
    if (valid) invalidNumbers.current.delete(fieldId);
    else invalidNumbers.current.add(fieldId);
  };

  const resetDraft = () => {
    setDraft(null);
    setTierError(null);
    setGeneration((value) => value + 1);
  };

  const save = async () => {
    const invalidNumber = [...invalidNumbers.current][0];
    if (invalidNumber) {
      document.getElementById(invalidNumber)?.focus();
      return;
    }
    // Budget-to-effort mapping picks the lowest tier that covers a budget, so the
    // tiers must not decrease from minimal to max.
    const tiers = current.monoize_reasoning_budget_tiers;
    const decreasing = BUDGET_TIERS.find((tier, index) => index > 0 && tiers[tier] < tiers[BUDGET_TIERS[index - 1]]);
    if (decreasing) {
      setTierError(t("capabilities.policies.errorTierOrder"));
      document.getElementById(`policy-tier-${decreasing}`)?.focus();
      return;
    }
    const patch = Object.fromEntries(
      (Object.keys(current) as (keyof PoliciesDraft)[])
        .filter((key) => JSON.stringify(current[key]) !== JSON.stringify(server[key]))
        .map((key) => [key, current[key]]),
    ) as Partial<SystemSettings>;
    setSaving(true);
    try {
      await patchSettingsOptimistic(patch);
      resetDraft();
      toast.success(t("capabilities.policies.saveSuccess"));
    } catch (saveError) {
      toastApiError(saveError, t, t("capabilities.policies.saveFailed"));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="space-y-6">
      {leaveGuard}
      {error ? <QueryError onRetry={() => mutate()} retrying={isValidating} stale={true} /> : null}
      <div key={generation} className="space-y-6">
        <Card>
          <CardHeader>
            <CardTitle>{t("capabilities.policies.toolRulesTitle")}</CardTitle>
            <CardDescription>{t("capabilities.policies.toolRulesDescription")}</CardDescription>
          </CardHeader>
          <CardContent className="grid gap-4 md:grid-cols-2">
            {TOOL_PROTOCOLS.map((protocol) => {
              const rules = current.monoize_protocol_tool_rules[protocol];
              const fieldId = (suffix: string) => `policy-tools-${protocol}-${suffix}`;
              return (
                <section key={protocol} className="flex flex-col gap-4 rounded-lg border p-4">
                  <h4 className="text-sm font-semibold">{PROVIDER_TYPE_CONFIG[protocol].label}</h4>
                  <CapabilityField
                    id={fieldId("exact")}
                    label={t("capabilities.policies.exactTypes")}
                    hint={t("capabilities.policies.exactTypesHint")}
                  >
                    <ListField
                      id={fieldId("exact")}
                      value={rules.exact_types}
                      separator="newline"
                      className="min-h-24 font-mono text-sm"
                      onValueChange={(exact_types) => updateToolRules(protocol, { exact_types })}
                    />
                  </CapabilityField>
                  <CapabilityField
                    id={fieldId("prefixes")}
                    label={t("capabilities.policies.prefixes")}
                    hint={t("capabilities.policies.prefixesHint")}
                  >
                    <ListField
                      id={fieldId("prefixes")}
                      value={rules.prefixes}
                      className="font-mono text-sm"
                      onValueChange={(prefixes) => updateToolRules(protocol, { prefixes })}
                    />
                  </CapabilityField>
                  <div className="flex items-start justify-between gap-4">
                    <div className="flex flex-col gap-1">
                      <Label htmlFor={fieldId("dated")}>{t("capabilities.policies.datedVersions")}</Label>
                      <p className="text-xs text-muted-foreground">{t("capabilities.policies.datedVersionsHint")}</p>
                    </div>
                    <Switch
                      id={fieldId("dated")}
                      checked={rules.dated_versions}
                      onCheckedChange={(dated_versions) => updateToolRules(protocol, { dated_versions })}
                    />
                  </div>
                </section>
              );
            })}
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle>{t("capabilities.policies.tiersTitle")}</CardTitle>
            <CardDescription>{t("capabilities.policies.tiersDescription")}</CardDescription>
          </CardHeader>
          <CardContent className="space-y-3">
            <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-6">
              {BUDGET_TIERS.map((tier) => (
                <CapabilityField key={tier} id={`policy-tier-${tier}`} label={tier}>
                  <NumberField
                    id={`policy-tier-${tier}`}
                    min={1}
                    value={current.monoize_reasoning_budget_tiers[tier]}
                    onValueChange={(value) => {
                      if (value === null) return;
                      setTierError(null);
                      update({
                        monoize_reasoning_budget_tiers: {
                          ...current.monoize_reasoning_budget_tiers,
                          [tier]: value,
                        },
                      });
                    }}
                    onValidityChange={validity(`policy-tier-${tier}`)}
                  />
                </CapabilityField>
              ))}
            </div>
            {tierError ? <FieldError>{tierError}</FieldError> : null}
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle>{t("capabilities.policies.sensitiveTitle")}</CardTitle>
            <CardDescription>{t("capabilities.policies.sensitiveDescription")}</CardDescription>
          </CardHeader>
          <CardContent>
            <CapabilityField id="policy-sensitive-fields" label={t("capabilities.policies.sensitiveFields")}>
              <ListField
                id="policy-sensitive-fields"
                value={current.monoize_billing_sensitive_fields}
                placeholder="service_tier, speed, inference_geo"
                className="font-mono text-sm"
                onValueChange={(monoize_billing_sensitive_fields) => update({ monoize_billing_sensitive_fields })}
              />
            </CapabilityField>
          </CardContent>
        </Card>
      </div>
      <SettingsSaveBar open={dirty || saving} saving={saving} onDiscard={resetDraft} onSave={() => void save()} />
    </div>
  );
}
