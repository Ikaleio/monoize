import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Info } from "lucide-react";
import { toast } from "sonner";
import {
  CapabilityField,
  CapabilityPatchFields,
  OptionalSelectField,
} from "@/components/capabilities/capability-fields";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { ListField } from "@/components/ui/list-field";
import { NumberField } from "@/components/ui/number-field";
import { StatusAlert } from "@/components/ui/status";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import type {
  CapabilityRuleView,
  ChatDialect,
  ModelCapabilityRule,
  ProviderProtocol,
  UpsertCapabilityRuleInput,
} from "@/lib/api";
import { apiErrorParam, toastApiError } from "@/lib/api-error";
import {
  BUDGET_TIERS,
  PROVIDER_PROTOCOLS,
  formatVersion,
  missingEffortTier,
  parseVersion,
  patchFromDraft,
  type CapabilityPatchDraft,
} from "@/lib/capabilities";
import { upsertCapabilityRuleOptimistic } from "@/lib/swr";
import { CHAT_DIALECTS, PROVIDER_TYPE_CONFIG } from "@/pages/providers/shared";
import type { RuleEditorTarget } from "./shared";

interface RuleForm {
  id: string;
  description: string;
  enabled: boolean;
  priority: number;
  protocol: ProviderProtocol | undefined;
  chatDialect: ChatDialect | undefined;
  family: string;
  exactModel: string;
  globPattern: string;
  minVersion: string;
  maxVersion: string;
  requiredTags: string[];
  excludedTags: string[];
  patch: CapabilityPatchDraft;
}

/** Field errors keyed by the invalid control's element id. */
type FieldErrors = Record<string, string>;

// Rules apply in ascending priority, so a new rule defaults to running after the builtins.
const DEFAULT_PRIORITY = 1000;

function formFromRule(rule: ModelCapabilityRule | null, id: string): RuleForm {
  return {
    id,
    description: rule?.description ?? "",
    enabled: rule?.enabled ?? true,
    priority: rule?.priority ?? DEFAULT_PRIORITY,
    protocol: rule?.matcher.protocol,
    chatDialect: rule?.matcher.chat_dialect,
    family: rule?.matcher.family ?? "",
    exactModel: rule?.matcher.exact_model ?? "",
    globPattern: rule?.matcher.glob_pattern ?? "",
    minVersion: formatVersion(rule?.matcher.min_version),
    maxVersion: formatVersion(rule?.matcher.max_version_exclusive),
    requiredTags: rule?.matcher.required_tags ?? [],
    excludedTags: rule?.matcher.excluded_tags ?? [],
    patch: rule?.patch ?? {},
  };
}

function buildInput(form: RuleForm): UpsertCapabilityRuleInput {
  return {
    enabled: form.enabled,
    priority: form.priority,
    matcher: {
      protocol: form.protocol,
      chat_dialect: form.protocol === "chat_completion" ? form.chatDialect : undefined,
      family: form.family.trim() || undefined,
      exact_model: form.exactModel.trim() || undefined,
      glob_pattern: form.globPattern.trim() || undefined,
      min_version: parseVersion(form.minVersion) ?? undefined,
      max_version_exclusive: parseVersion(form.maxVersion) ?? undefined,
      required_tags: form.requiredTags,
      excluded_tags: form.excludedTags,
    },
    patch: patchFromDraft(form.patch),
    description: form.description.trim() || undefined,
  };
}

/** Create, override, or edit one capability rule. */
export function RuleEditorDialog({
  target,
  rules,
  onOpenChange,
}: {
  target: RuleEditorTarget | null;
  rules: CapabilityRuleView[];
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useTranslation();
  const formId = useId();
  const [form, setForm] = useState<RuleForm>(() => formFromRule(null, ""));
  const [initialForm, setInitialForm] = useState<RuleForm>(form);
  const [errors, setErrors] = useState<FieldErrors>({});
  const [saving, setSaving] = useState(false);
  // NumberField keeps invalid text local; saving then would store the last valid value.
  const invalidNumbers = useRef<Set<string>>(new Set());

  useEffect(() => {
    if (!target) return;
    const initial =
      target.mode === "edit"
        ? formFromRule(target.rule, target.rule.id)
        : formFromRule(target.template, "");
    setForm(initial);
    setInitialForm(initial);
    setErrors({});
    invalidNumbers.current = new Set();
  }, [target]);

  const isCreate = target?.mode === "create";
  const editRule = target?.mode === "edit" ? target.rule : null;
  const dirty = target !== null && JSON.stringify(form) !== JSON.stringify(initialForm);

  const id = (suffix: string) => `${formId}-${suffix}`;
  const clearError = (fieldId: string) =>
    setErrors((previous) => {
      if (!(fieldId in previous)) return previous;
      const next = { ...previous };
      delete next[fieldId];
      return next;
    });
  const validity = (fieldId: string) => (valid: boolean) => {
    if (valid) invalidNumbers.current.delete(fieldId);
    else invalidNumbers.current.add(fieldId);
  };

  /** Errors in DOM order, so the first key is the first invalid control. */
  const validate = (): FieldErrors => {
    const next: FieldErrors = {};
    if (isCreate) {
      const ruleId = form.id.trim();
      if (!ruleId) next[id("id")] = t("capabilities.editor.errorIdRequired");
      else if (/\s/.test(ruleId)) next[id("id")] = t("capabilities.editor.errorIdWhitespace");
      else if (rules.some((rule) => rule.id === ruleId)) next[id("id")] = t("capabilities.rules.errorIdExists");
      else if (ruleId.startsWith("builtin:")) next[id("id")] = t("capabilities.rules.errorIdReserved");
    }
    const minVersion = parseVersion(form.minVersion);
    const maxVersion = parseVersion(form.maxVersion);
    if (minVersion === null) next[id("min-version")] = t("capabilities.rules.errorVersion");
    if (maxVersion === null) {
      next[id("max-version")] = t("capabilities.rules.errorVersion");
    } else if (
      minVersion &&
      maxVersion &&
      (minVersion[0] > maxVersion[0] || (minVersion[0] === maxVersion[0] && minVersion[1] >= maxVersion[1]))
    ) {
      next[id("max-version")] = t("capabilities.rules.errorVersionOrder");
    }
    const missingTier = missingEffortTier(form.patch);
    if (missingTier) next[id(`effort-${missingTier}`)] = t("capabilities.rules.errorEffortBudgets");
    return next;
  };

  const focusControl = (controlId: string) => {
    const element = document.getElementById(controlId);
    element?.closest("details")?.setAttribute("open", "");
    element?.focus();
    element?.scrollIntoView({ block: "center" });
  };

  const save = async () => {
    if (saving || !target) return;
    const invalidNumber = [...invalidNumbers.current][0];
    if (invalidNumber) {
      focusControl(invalidNumber);
      return;
    }
    const nextErrors = validate();
    setErrors(nextErrors);
    const firstInvalid = Object.keys(nextErrors)[0];
    if (firstInvalid) {
      focusControl(firstInvalid);
      return;
    }
    setSaving(true);
    try {
      await upsertCapabilityRuleOptimistic(
        editRule ? editRule.id : form.id.trim(),
        buildInput(form),
        rules,
        (error) => {
          const field = apiErrorParam(error)?.match(/^patch\.(.+)$/)?.[1];
          if (!field) {
            toastApiError(error, t, t("capabilities.rules.saveFailed"));
            return;
          }
          // Effort budget errors show under the tiers; other patch errors above the sections.
          // Either way the named control (`patch.a.b` → `<form>-a-b`) takes focus.
          const effortBudgets = field === "effort_budgets";
          const control = effortBudgets ? "effort-minimal" : field.replaceAll(".", "-");
          setErrors({ [id(effortBudgets ? control : "patch")]: t("capabilities.rules.patchRejected") });
          focusControl(id(control));
        },
      );
      toast.success(t("capabilities.rules.saveSuccess"));
      onOpenChange(false);
    } catch {
      return;
    } finally {
      setSaving(false);
    }
  };

  const textField = (
    key: "family" | "exactModel" | "globPattern" | "minVersion" | "maxVersion",
    fieldId: string,
    label: string,
    placeholder: string,
    hint?: string,
  ) => (
    <CapabilityField id={id(fieldId)} label={label} hint={hint}>
      <Input
        id={id(fieldId)}
        value={form[key]}
        placeholder={placeholder}
        className="font-mono"
        autoComplete="off"
        aria-invalid={errors[id(fieldId)] ? true : undefined}
        aria-describedby={errors[id(fieldId)] ? id(`${fieldId}-error`) : undefined}
        onChange={(event) => {
          clearError(id(fieldId));
          setForm((previous) => ({ ...previous, [key]: event.target.value }));
        }}
      />
      {errors[id(fieldId)] ? (
        <FieldError id={id(`${fieldId}-error`)}>{errors[id(fieldId)]}</FieldError>
      ) : null}
    </CapabilityField>
  );

  const tierError = BUDGET_TIERS.map((tier) => errors[id(`effort-${tier}`)]).find(Boolean);

  return (
    <Dialog open={!!target} onOpenChange={onOpenChange}>
      <DialogContent
        dirty={dirty}
        className="flex max-h-[calc(100dvh-2rem)] flex-col overflow-hidden p-0 sm:max-h-[calc(100dvh-3rem)] sm:max-w-3xl"
      >
        <DialogHeader className="shrink-0 border-b px-6 py-4">
          <DialogTitle className={editRule ? "truncate font-mono text-base" : undefined}>
            {editRule ? editRule.id : t("capabilities.rules.createTitle")}
          </DialogTitle>
          <DialogDescription>{t("capabilities.rules.editorDescription")}</DialogDescription>
        </DialogHeader>

        <form
          noValidate
          className="flex min-h-0 flex-1 flex-col"
          onSubmit={(event) => {
            event.preventDefault();
            void save();
          }}
        >
          {/* `relative` keeps Radix's hidden native inputs inside this scroller; otherwise
              they overflow the clipped dialog frame, which focus then scrolls out of place. */}
          <div className="relative min-h-0 flex-1 space-y-5 overflow-y-auto scrollbar-gutter-stable px-6 py-4">
            {editRule && editRule.origin !== "custom" ? (
              <StatusAlert
                variant="info"
                icon={<Info className="size-4" aria-hidden="true" />}
                description={
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <span className="min-w-0 flex-1 basis-60">{t("capabilities.rules.builtinNotice")}</span>
                    {editRule.origin === "builtin_override" && editRule.builtin_default ? (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => {
                          setErrors({});
                          setForm(formFromRule(editRule.builtin_default, editRule.id));
                        }}
                      >
                        {t("capabilities.rules.loadBuiltin")}
                      </Button>
                    ) : null}
                  </div>
                }
              />
            ) : null}

            <div className="grid gap-4 sm:grid-cols-2">
              {isCreate ? (
                <CapabilityField
                  id={id("id")}
                  label={t("capabilities.editor.id")}
                  hint={t("capabilities.rules.idHint")}
                  className="sm:col-span-2"
                >
                  <Input
                    id={id("id")}
                    value={form.id}
                    placeholder="custom:claude-opus-6"
                    className="font-mono"
                    autoComplete="off"
                    aria-required
                    aria-invalid={errors[id("id")] ? true : undefined}
                    aria-describedby={errors[id("id")] ? id("id-error") : undefined}
                    onChange={(event) => {
                      clearError(id("id"));
                      setForm((previous) => ({ ...previous, id: event.target.value }));
                    }}
                  />
                  {errors[id("id")] ? <FieldError id={id("id-error")}>{errors[id("id")]}</FieldError> : null}
                </CapabilityField>
              ) : null}
              <CapabilityField id={id("description")} label={t("capabilities.editor.description")} className="sm:col-span-2">
                <Textarea
                  id={id("description")}
                  rows={2}
                  value={form.description}
                  onChange={(event) => setForm((previous) => ({ ...previous, description: event.target.value }))}
                />
              </CapabilityField>
              <CapabilityField id={id("priority")} label={t("capabilities.editor.priority")} hint={t("capabilities.rules.priorityHint")}>
                <NumberField
                  id={id("priority")}
                  value={form.priority}
                  onValueChange={(priority) => {
                    if (priority !== null) setForm((previous) => ({ ...previous, priority }));
                  }}
                  onValidityChange={validity(id("priority"))}
                />
              </CapabilityField>
              <div className="flex items-center justify-between gap-4 self-start rounded-lg border p-3 sm:mt-7">
                <Label htmlFor={id("enabled")}>{t("common.enabled")}</Label>
                <Switch
                  id={id("enabled")}
                  checked={form.enabled}
                  onCheckedChange={(enabled) => setForm((previous) => ({ ...previous, enabled }))}
                />
              </div>
            </div>

            <section className="space-y-3">
              <div>
                <h3 className="text-sm font-semibold">{t("capabilities.rules.matchTitle")}</h3>
                <p className="mt-1 text-sm text-muted-foreground">{t("capabilities.rules.matchDescription")}</p>
              </div>
              <div className="grid gap-4 rounded-lg border p-3 sm:grid-cols-2">
                <OptionalSelectField
                  id={id("protocol")}
                  label={t("capabilities.editor.protocol")}
                  value={form.protocol}
                  options={PROVIDER_PROTOCOLS}
                  optionLabel={(protocol) => PROVIDER_TYPE_CONFIG[protocol].label}
                  unsetLabel={t("capabilities.rules.anyProtocol")}
                  onChange={(protocol) => setForm((previous) => ({ ...previous, protocol }))}
                />
                {form.protocol === "chat_completion" ? (
                  <OptionalSelectField
                    id={id("chat-dialect")}
                    label={t("providers.chatDialect")}
                    value={form.chatDialect}
                    options={CHAT_DIALECTS}
                    optionLabel={(dialect) => t(`providers.chatDialects.${dialect}`)}
                    unsetLabel={t("capabilities.rules.anyDialect")}
                    onChange={(chatDialect) => setForm((previous) => ({ ...previous, chatDialect }))}
                  />
                ) : (
                  <div className="hidden sm:block" />
                )}
                {textField("family", "family", t("capabilities.editor.family"), "claude-opus", t("capabilities.rules.familyHint"))}
                <div className="grid grid-cols-2 gap-4">
                  {textField("minVersion", "min-version", t("capabilities.rules.minVersion"), "4.6")}
                  {textField("maxVersion", "max-version", t("capabilities.rules.maxVersion"), "5.0")}
                </div>
                {textField("exactModel", "exact-model", t("capabilities.rules.exactModel"), "claude-opus-4-7")}
                {textField("globPattern", "glob", t("capabilities.rules.globPattern"), "claude-*-thinking")}
                <CapabilityField id={id("required-tags")} label={t("capabilities.rules.requiredTags")}>
                  <ListField
                    id={id("required-tags")}
                    value={form.requiredTags}
                    placeholder="preview"
                    className="font-mono"
                    onValueChange={(requiredTags) => setForm((previous) => ({ ...previous, requiredTags }))}
                  />
                </CapabilityField>
                <CapabilityField id={id("excluded-tags")} label={t("capabilities.rules.excludedTags")}>
                  <ListField
                    id={id("excluded-tags")}
                    value={form.excludedTags}
                    placeholder="image"
                    className="font-mono"
                    onValueChange={(excludedTags) => setForm((previous) => ({ ...previous, excludedTags }))}
                  />
                </CapabilityField>
              </div>
            </section>

            <section className="space-y-3">
              <div>
                <h3 className="text-sm font-semibold">{t("capabilities.rules.patchTitle")}</h3>
                <p className="mt-1 text-sm text-muted-foreground">{t("capabilities.rules.patchDescription")}</p>
              </div>

              {errors[id("patch")] ? <FieldError>{errors[id("patch")]}</FieldError> : null}

              <CapabilityPatchFields
                idPrefix={formId}
                value={form.patch}
                initialValue={initialForm.patch}
                showChatPaths={form.protocol === undefined || form.protocol === "chat_completion"}
                onChange={(patch) => {
                  clearError(id("patch"));
                  if (patch.effort_budgets !== form.patch.effort_budgets) {
                    for (const tier of BUDGET_TIERS) clearError(id(`effort-${tier}`));
                  }
                  setForm((previous) => ({ ...previous, patch }));
                }}
                validity={validity}
                effortBudgetsError={tierError}
              />
            </section>
          </div>

          <DialogFooter className="shrink-0 border-t px-6 pb-6 pt-4">
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" disabled={saving}>
              {saving ? t("common.saving") : t("common.save")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
