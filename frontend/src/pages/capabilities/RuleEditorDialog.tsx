import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight, Info } from "lucide-react";
import { toast } from "sonner";
import {
  CapabilityField,
  OptionalNumberField,
  OptionalSelectField,
  SamplingFields,
  TriStateField,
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
  CapabilityPatch,
  CapabilityRuleView,
  ChatDialect,
  ModelCapabilityRule,
  ProviderProtocol,
  ReasoningBudgetTiers,
  UpsertCapabilityRuleInput,
} from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import {
  BUDGET_TIERS,
  DISABLED_THINKING_WIRES,
  MAX_TOKENS_FIELDS,
  PROVIDER_PROTOCOLS,
  REASONING_STYLES,
  compactOverrides,
  formatVersion,
  parseVersion,
} from "@/lib/capabilities";
import { upsertCapabilityRuleOptimistic } from "@/lib/swr";
import { CHAT_DIALECTS, PROVIDER_TYPE_CONFIG } from "@/pages/providers/shared";
import type { RuleEditorTarget } from "./shared";

type PatchForm = Omit<CapabilityPatch, "effort_budgets">;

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
  patch: PatchForm;
  /** Edited one tier at a time; saved only when all six are set. */
  effortBudgets: Partial<ReasoningBudgetTiers>;
}

/** Field errors keyed by the invalid control's element id. */
type FieldErrors = Record<string, string>;

// Rules apply in ascending priority, so a new rule defaults to running after the builtins.
const DEFAULT_PRIORITY = 1000;

const REASONING_FLAGS = ["budget_can_disable", "rejects_forced_tool_choice_with_adaptive"] as const;
const OUTPUT_FLAGS = ["stream_options_include_usage", "chat_reasoning_details"] as const;
const TOOL_FLAGS = [
  "supports_explicit_cache_breakpoints",
  "requires_call_signatures",
  "supports_media_resolution",
] as const;
const IMAGE_FLAGS = [
  "image_output",
  "extended_image_ratios",
  "responses_image_tool_model_passthrough",
] as const;

type FlagKey =
  | (typeof REASONING_FLAGS)[number]
  | (typeof OUTPUT_FLAGS)[number]
  | (typeof TOOL_FLAGS)[number]
  | (typeof IMAGE_FLAGS)[number];

type Section = "reasoning" | "sampling" | "output" | "tools" | "images";

const SECTION_KEYS: Record<Section, readonly (keyof PatchForm)[]> = {
  reasoning: [
    "reasoning_style",
    "supported_efforts",
    "disabled_thinking_wire",
    "budget_min",
    "budget_max",
    ...REASONING_FLAGS,
  ],
  sampling: ["sampling"],
  output: ["default_max_tokens", "max_tokens_field", ...OUTPUT_FLAGS],
  tools: TOOL_FLAGS,
  images: ["image_sizes", ...IMAGE_FLAGS],
};

function formFromRule(rule: ModelCapabilityRule | null, id: string): RuleForm {
  const { effort_budgets, ...patch } = rule?.patch ?? {};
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
    patch,
    effortBudgets: effort_budgets ?? {},
  };
}

function buildInput(form: RuleForm): UpsertCapabilityRuleInput {
  const tiersComplete = BUDGET_TIERS.every((tier) => form.effortBudgets[tier] !== undefined);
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
    patch: compactOverrides<CapabilityPatch>({
      ...form.patch,
      effort_budgets: tiersComplete ? (form.effortBudgets as ReasoningBudgetTiers) : undefined,
    }),
    description: form.description.trim() || undefined,
  };
}

function setCount(form: RuleForm, section: Section): number {
  if (section === "sampling") {
    return Object.values(form.patch.sampling ?? {}).filter((value) => value !== undefined).length;
  }
  const count = SECTION_KEYS[section].filter((key) => form.patch[key] !== undefined).length;
  return section === "reasoning" && Object.keys(form.effortBudgets).length > 0 ? count + 1 : count;
}

function PatchSection({
  title,
  count,
  defaultOpen,
  children,
}: {
  title: string;
  count: number;
  defaultOpen: boolean;
  children: ReactNode;
}) {
  const { t } = useTranslation();
  return (
    <details className="group rounded-lg border" open={defaultOpen || undefined}>
      <summary className="flex cursor-pointer list-none items-center justify-between gap-3 p-3">
        <span className="text-sm font-medium">{title}</span>
        <span className="flex items-center gap-2 text-sm text-muted-foreground">
          {count > 0 ? t("capabilities.editor.setCount", { count }) : t("capabilities.editor.noneSet")}
          <ChevronRight className="size-4 transition-transform group-open:rotate-90" aria-hidden="true" />
        </span>
      </summary>
      <div className="grid gap-4 border-t p-3 sm:grid-cols-2">{children}</div>
    </details>
  );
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
  const unsetLabel = t("capabilities.editor.inherit");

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
  const setPatch = <K extends keyof PatchForm>(key: K, value: PatchForm[K]) =>
    setForm((previous) => ({ ...previous, patch: { ...previous.patch, [key]: value } }));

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
    const missingTier = BUDGET_TIERS.find((tier) => form.effortBudgets[tier] === undefined);
    if (Object.keys(form.effortBudgets).length > 0 && missingTier) {
      next[id(`effort-${missingTier}`)] = t("capabilities.rules.errorEffortBudgets");
    }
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
        (error) => toastApiError(error, t, t("capabilities.rules.saveFailed")),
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

  const flagFields = (keys: readonly FlagKey[]) =>
    keys.map((key) => (
      <TriStateField
        key={key}
        id={id(key)}
        label={t(`capabilities.fields.${key}`)}
        value={form.patch[key]}
        unsetLabel={unsetLabel}
        onChange={(value) => setPatch(key, value)}
      />
    ));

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

              <PatchSection
                title={t("capabilities.editor.sectionReasoning")}
                count={setCount(form, "reasoning")}
                defaultOpen={setCount(initialForm, "reasoning") > 0}
              >
                <OptionalSelectField
                  id={id("reasoning_style")}
                  label={t("capabilities.fields.reasoning_style")}
                  value={form.patch.reasoning_style}
                  options={REASONING_STYLES}
                  optionLabel={(style) => t(`capabilities.reasoningStyles.${style}`)}
                  unsetLabel={unsetLabel}
                  onChange={(value) => setPatch("reasoning_style", value)}
                />
                <OptionalSelectField
                  id={id("disabled_thinking_wire")}
                  label={t("capabilities.fields.disabled_thinking_wire")}
                  value={form.patch.disabled_thinking_wire}
                  options={DISABLED_THINKING_WIRES}
                  unsetLabel={unsetLabel}
                  onChange={(value) => setPatch("disabled_thinking_wire", value)}
                />
                <CapabilityField
                  id={id("supported_efforts")}
                  label={t("capabilities.fields.supported_efforts")}
                  hint={t("capabilities.editor.supportedEffortsHint")}
                  className="sm:col-span-2"
                >
                  <ListField
                    id={id("supported_efforts")}
                    value={form.patch.supported_efforts ?? []}
                    placeholder="low, medium, high"
                    className="font-mono"
                    onValueChange={(efforts) => setPatch("supported_efforts", efforts.length > 0 ? efforts : undefined)}
                  />
                </CapabilityField>
                <OptionalNumberField
                  id={id("budget_min")}
                  label={t("capabilities.fields.budget_min")}
                  min={0}
                  value={form.patch.budget_min}
                  onChange={(value) => setPatch("budget_min", value)}
                  validity={validity}
                />
                <OptionalNumberField
                  id={id("budget_max")}
                  label={t("capabilities.fields.budget_max")}
                  min={0}
                  value={form.patch.budget_max}
                  onChange={(value) => setPatch("budget_max", value)}
                  validity={validity}
                />
                {flagFields(REASONING_FLAGS)}
                <div className="flex flex-col gap-3 sm:col-span-2">
                  <div>
                    <p className="text-sm font-medium">{t("capabilities.fields.effort_budgets")}</p>
                    <p className="mt-1 text-xs text-muted-foreground">{t("capabilities.editor.effortBudgetsHint")}</p>
                  </div>
                  <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
                    {BUDGET_TIERS.map((tier) => (
                      <OptionalNumberField
                        key={tier}
                        id={id(`effort-${tier}`)}
                        label={tier}
                        min={0}
                        value={form.effortBudgets[tier]}
                        onChange={(value) => {
                          for (const each of BUDGET_TIERS) clearError(id(`effort-${each}`));
                          setForm((previous) => {
                            const effortBudgets = { ...previous.effortBudgets };
                            if (value === undefined) delete effortBudgets[tier];
                            else effortBudgets[tier] = value;
                            return { ...previous, effortBudgets };
                          });
                        }}
                        validity={validity}
                      />
                    ))}
                  </div>
                  {tierError ? <FieldError>{tierError}</FieldError> : null}
                </div>
              </PatchSection>

              <PatchSection
                title={t("capabilities.fields.sampling")}
                count={setCount(form, "sampling")}
                defaultOpen={setCount(initialForm, "sampling") > 0}
              >
                <p className="text-xs text-muted-foreground sm:col-span-2">{t("capabilities.fields.samplingHint")}</p>
                <SamplingFields
                  idPrefix={id("sampling")}
                  value={form.patch.sampling ?? {}}
                  unsetLabel={unsetLabel}
                  onChange={(sampling) => setPatch("sampling", sampling)}
                  validity={validity}
                />
              </PatchSection>

              <PatchSection
                title={t("capabilities.editor.sectionOutput")}
                count={setCount(form, "output")}
                defaultOpen={setCount(initialForm, "output") > 0}
              >
                <OptionalNumberField
                  id={id("default_max_tokens")}
                  label={t("capabilities.fields.default_max_tokens")}
                  min={1}
                  value={form.patch.default_max_tokens}
                  onChange={(value) => setPatch("default_max_tokens", value)}
                  validity={validity}
                />
                <OptionalSelectField
                  id={id("max_tokens_field")}
                  label={t("capabilities.fields.max_tokens_field")}
                  value={form.patch.max_tokens_field}
                  options={MAX_TOKENS_FIELDS}
                  unsetLabel={unsetLabel}
                  onChange={(value) => setPatch("max_tokens_field", value)}
                />
                {flagFields(OUTPUT_FLAGS)}
              </PatchSection>

              <PatchSection
                title={t("capabilities.editor.sectionTools")}
                count={setCount(form, "tools")}
                defaultOpen={setCount(initialForm, "tools") > 0}
              >
                {flagFields(TOOL_FLAGS)}
              </PatchSection>

              <PatchSection
                title={t("capabilities.editor.sectionImages")}
                count={setCount(form, "images")}
                defaultOpen={setCount(initialForm, "images") > 0}
              >
                {flagFields(IMAGE_FLAGS)}
                <CapabilityField
                  id={id("image_sizes")}
                  label={t("capabilities.fields.image_sizes")}
                  hint={t("capabilities.editor.imageSizesHint")}
                  className="sm:col-span-2"
                >
                  <ListField
                    id={id("image_sizes")}
                    value={form.patch.image_sizes ?? []}
                    placeholder="1K, 2K, 4K"
                    className="font-mono"
                    onValueChange={(sizes) => setPatch("image_sizes", sizes.length > 0 ? sizes : undefined)}
                  />
                </CapabilityField>
              </PatchSection>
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
