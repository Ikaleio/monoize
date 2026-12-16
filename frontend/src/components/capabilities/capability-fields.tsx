import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight } from "lucide-react";
import { FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { ListField } from "@/components/ui/list-field";
import { NumberField } from "@/components/ui/number-field";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import type { SamplingConstraints } from "@/lib/api";
import {
  BUDGET_TIERS,
  CHAT_PATH_FIELDS,
  CHAT_PATH_PATTERN,
  DISABLED_THINKING_WIRES,
  IMAGE_FLAGS,
  MAX_TOKENS_FIELDS,
  OUTPUT_FLAGS,
  REASONING_FLAGS,
  REASONING_STYLES,
  SUMMARY_REQUEST_MAX_BYTES,
  TOOL_FLAGS,
  parseSummaryRequest,
  patchSectionCount,
  type CapabilityFlag,
  type CapabilityPatchDraft,
  type PatchSection,
} from "@/lib/capabilities";
import { cn } from "@/lib/utils";

/** Reports NumberField validity by control id, so a form can refuse to save invalid text. */
export type ValidityTracker = (id: string) => (valid: boolean) => void;

// Radix Select reserves the empty string, so "unset" needs its own item value.
const UNSET = "__unset";

export function CapabilityField({
  id,
  label,
  hint,
  className,
  children,
}: {
  id: string;
  label: string;
  hint?: ReactNode;
  className?: string;
  children: ReactNode;
}) {
  return (
    <div className={cn("flex min-w-0 flex-col gap-2", className)}>
      <Label htmlFor={id}>{label}</Label>
      {children}
      {hint ? <p id={`${id}-hint`} className="text-xs text-muted-foreground">{hint}</p> : null}
    </div>
  );
}

/** Select whose first item leaves the value unset. Options render as mono wire values by default. */
export function OptionalSelectField<T extends string>({
  id,
  label,
  hint,
  error,
  className,
  value,
  options,
  optionLabel,
  unsetLabel,
  onChange,
}: {
  id: string;
  label: string;
  hint?: ReactNode;
  error?: string;
  className?: string;
  value: T | undefined;
  options: readonly T[];
  optionLabel?: (option: T) => string;
  unsetLabel: string;
  onChange: (value: T | undefined) => void;
}) {
  return (
    <CapabilityField id={id} label={label} hint={hint} className={className}>
      <Select
        value={value ?? UNSET}
        onValueChange={(next) => {
          // Inside a <form>, Radix's hidden native <select> reports "" when the controlled
          // value changes before its options mount (an editor dialog loading a rule).
          // No item uses "", so that report never names a choice.
          if (next === "") return;
          onChange(next === UNSET ? undefined : (next as T));
        }}
      >
        <SelectTrigger
          id={id}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? `${id}-error` : hint ? `${id}-hint` : undefined}
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectGroup>
            <SelectItem value={UNSET}>{unsetLabel}</SelectItem>
            {options.map((option) => (
              <SelectItem key={option} value={option}>
                {optionLabel ? optionLabel(option) : <span className="font-mono">{option}</span>}
              </SelectItem>
            ))}
          </SelectGroup>
        </SelectContent>
      </Select>
      {error ? <FieldError id={`${id}-error`}>{error}</FieldError> : null}
    </CapabilityField>
  );
}

const ON_OFF = ["on", "off"] as const;

export function TriStateField({
  id,
  label,
  hint,
  error,
  className,
  value,
  unsetLabel,
  onChange,
}: {
  id: string;
  label: string;
  hint?: ReactNode;
  error?: string;
  className?: string;
  value: boolean | undefined;
  unsetLabel: string;
  onChange: (value: boolean | undefined) => void;
}) {
  const { t } = useTranslation();
  return (
    <OptionalSelectField
      id={id}
      label={label}
      hint={hint}
      error={error}
      className={className}
      value={value === undefined ? undefined : value ? "on" : "off"}
      options={ON_OFF}
      optionLabel={(option) => t(option === "on" ? "settings.valueOn" : "settings.valueOff")}
      unsetLabel={unsetLabel}
      onChange={(next) => onChange(next === undefined ? undefined : next === "on")}
    />
  );
}

export function OptionalNumberField({
  id,
  label,
  hint,
  className,
  value,
  min,
  max,
  integer = true,
  placeholder,
  onChange,
  validity,
}: {
  id: string;
  label: string;
  hint?: ReactNode;
  className?: string;
  value: number | undefined;
  min?: number;
  max?: number;
  integer?: boolean;
  placeholder?: string;
  onChange: (value: number | undefined) => void;
  validity?: ValidityTracker;
}) {
  return (
    <CapabilityField id={id} label={label} hint={hint} className={className}>
      <NumberField
        id={id}
        allowEmpty
        integer={integer}
        min={min}
        max={max}
        value={value ?? null}
        placeholder={placeholder}
        onValueChange={(next) => onChange(next ?? undefined)}
        onValidityChange={validity?.(id)}
      />
    </CapabilityField>
  );
}

/**
 * Text control that keeps the typed text and commits it on blur, or on Enter in one line (DS75).
 * Empty text unsets the value. While `parse` rejects the text, its error shows under the control,
 * the stored value stays at the last valid one, and `validity` reports the control invalid.
 * `format` must be a stable function.
 */
function CommittedTextField<T>({
  id,
  label,
  hint,
  className,
  value,
  format,
  parse,
  multiline = false,
  placeholder,
  onChange,
  validity,
}: {
  id: string;
  label: string;
  hint?: ReactNode;
  className?: string;
  value: T | undefined;
  format: (value: T) => string;
  parse: (text: string) => { value: T } | { error: string };
  multiline?: boolean;
  placeholder?: string;
  onChange: (value: T | undefined) => void;
  validity?: ValidityTracker;
}) {
  const formatted = useMemo(() => (value === undefined ? "" : format(value)), [value, format]);
  const [text, setText] = useState(formatted);
  const [error, setError] = useState<string | null>(null);
  const [focused, setFocused] = useState(false);
  // The formatted value `text` represents. A different value from the parent (reset, discard,
  // refetch) replaces the text, but never while the user is typing.
  const [syncedText, setSyncedText] = useState(formatted);
  if (!focused && formatted !== syncedText) {
    setSyncedText(formatted);
    setText(formatted);
    setError(null);
  }

  const onValidityChange = validity?.(id);
  const onValidityChangeRef = useRef(onValidityChange);
  const reportedValidRef = useRef(true);
  useEffect(() => {
    onValidityChangeRef.current = onValidityChange;
  }, [onValidityChange]);
  useEffect(() => {
    const valid = error === null;
    if (reportedValidRef.current === valid) return;
    reportedValidRef.current = valid;
    onValidityChangeRef.current?.(valid);
  }, [error]);
  // A removed control must not keep its form blocked.
  useEffect(
    () => () => {
      if (!reportedValidRef.current) onValidityChangeRef.current?.(true);
    },
    [],
  );

  const commit = () => {
    const trimmed = text.trim();
    const result: { value: T | undefined } | { error: string } =
      trimmed === "" ? { value: undefined } : parse(trimmed);
    if ("error" in result) {
      setError(result.error);
      return;
    }
    const next = result.value === undefined ? "" : format(result.value);
    setError(null);
    setText(trimmed);
    setSyncedText(next);
    if (next !== formatted) onChange(result.value);
  };

  const errorId = `${id}-error`;
  const shared = {
    id,
    value: text,
    placeholder,
    autoComplete: "off",
    spellCheck: false,
    className: "font-mono",
    "aria-invalid": error ? true : undefined,
    "aria-describedby": error ? errorId : undefined,
    onFocus: () => setFocused(true),
    onBlur: () => {
      setFocused(false);
      commit();
    },
  };

  return (
    <CapabilityField id={id} label={label} hint={hint} className={className}>
      {multiline ? (
        <Textarea {...shared} rows={3} onChange={(event) => setText(event.target.value)} />
      ) : (
        <Input
          {...shared}
          onChange={(event) => setText(event.target.value)}
          onKeyDown={(event) => {
            // Enter submits the surrounding form without a blur, so commit first.
            if (event.key === "Enter") commit();
          }}
        />
      )}
      {error ? <FieldError id={errorId}>{error}</FieldError> : null}
    </CapabilityField>
  );
}

const SAMPLING_SWITCHES = ["allow_temperature", "allow_top_p", "allow_top_k", "thinking_allow_top_k"] as const;
const SAMPLING_THINKING_BOUNDS = [
  ["thinking_temperature", undefined],
  ["thinking_top_p_min", 1],
  ["thinking_top_p_max", 1],
] as const;

/**
 * The sampling constraints as fields of a two-column grid. `unsetLabel` names what an
 * unset constraint means at the call site (inherit an earlier rule, or the model default).
 */
export function SamplingFields({
  idPrefix,
  value,
  unsetLabel,
  onChange,
  validity,
}: {
  idPrefix: string;
  value: SamplingConstraints;
  unsetLabel: string;
  onChange: (value: SamplingConstraints) => void;
  validity?: ValidityTracker;
}) {
  const { t } = useTranslation();
  return (
    <>
      {SAMPLING_SWITCHES.map((key) => (
        <TriStateField
          key={key}
          id={`${idPrefix}-${key}`}
          label={t(`capabilities.fields.${key}`)}
          value={value[key]}
          unsetLabel={unsetLabel}
          onChange={(next) => onChange({ ...value, [key]: next })}
        />
      ))}
      {SAMPLING_THINKING_BOUNDS.map(([key, max]) => (
        <OptionalNumberField
          key={key}
          id={`${idPrefix}-${key}`}
          label={t(`capabilities.fields.${key}`)}
          integer={false}
          min={0}
          max={max}
          value={value[key]}
          onChange={(next) => onChange({ ...value, [key]: next })}
          validity={validity}
        />
      ))}
    </>
  );
}

const HINTED_FIELDS: Record<string, true> = {
  stream_options_include_usage: true,
  max_tokens_field: true,
  chat_reasoning_details: true,
  supports_explicit_cache_breakpoints: true,
};

const CHAT_PATH_PLACEHOLDERS: Record<(typeof CHAT_PATH_FIELDS)[number], string> = {
  chat_reasoning_path: "reasoning_content",
  chat_reasoning_summary_path: "reasoning_summary",
  chat_encrypted_reasoning_path: "encrypted_reasoning",
  chat_tool_call_signature_path: "extra_content.google.thought_signature",
};
const SUMMARY_REQUEST_PLACEHOLDER = '{"extra_body":{"google":{"thinking_config":{"include_thoughts":true}}}}';
const formatChatPath = (path: string) => path;

function PatchSectionDetails({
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
    <details className="group/section rounded-lg border" open={defaultOpen || undefined}>
      <summary className="flex cursor-pointer list-none items-center justify-between gap-3 p-3">
        <span className="min-w-0 text-sm font-medium">{title}</span>
        <span className="flex shrink-0 items-center gap-2 whitespace-nowrap text-sm text-muted-foreground">
          {count > 0 ? t("capabilities.editor.setCount", { count }) : t("capabilities.editor.noneSet")}
          <ChevronRight className="size-4 transition-transform group-open/section:rotate-90" aria-hidden="true" />
        </span>
      </summary>
      <div className="grid gap-4 border-t p-3 sm:grid-cols-2">{children}</div>
    </details>
  );
}

/**
 * Every CapabilityPatch field in collapsible sections; unset fields inherit. Sections that set a
 * field in `initialValue` start open. Control ids are `<idPrefix>-<field>`, and the effort tiers
 * are `<idPrefix>-effort-<tier>`. The Chat Completions field paths show only when
 * `showChatPaths` is set; while hidden, their values stay as they are.
 */
export function CapabilityPatchFields({
  idPrefix,
  value,
  initialValue,
  showChatPaths,
  onChange,
  validity,
  effortBudgetsError,
}: {
  idPrefix: string;
  value: CapabilityPatchDraft;
  initialValue: CapabilityPatchDraft;
  /** Whether the patch can apply to a Chat Completions attempt. */
  showChatPaths: boolean;
  onChange: (value: CapabilityPatchDraft) => void;
  validity?: ValidityTracker;
  effortBudgetsError?: string;
}) {
  const { t } = useTranslation();
  const unsetLabel = t("capabilities.editor.inherit");
  const id = (suffix: string) => `${idPrefix}-${suffix}`;
  const hint = (key: string) => (HINTED_FIELDS[key] ? t(`capabilities.fields.${key}Hint`) : undefined);
  const set = <K extends keyof CapabilityPatchDraft>(key: K, next: CapabilityPatchDraft[K]) =>
    onChange({ ...value, [key]: next });
  const section = (name: PatchSection, title: string, children: ReactNode) => (
    <PatchSectionDetails
      title={title}
      count={patchSectionCount(value, name)}
      defaultOpen={patchSectionCount(initialValue, name) > 0}
    >
      {children}
    </PatchSectionDetails>
  );
  const flagFields = (keys: readonly CapabilityFlag[]) =>
    keys.map((key) => (
      <TriStateField
        key={key}
        id={id(key)}
        label={t(`capabilities.fields.${key}`)}
        hint={hint(key)}
        value={value[key]}
        unsetLabel={unsetLabel}
        onChange={(next) => set(key, next)}
      />
    ));

  return (
    <>
      {section(
        "reasoning",
        t("capabilities.editor.sectionReasoning"),
        <>
          <OptionalSelectField
            id={id("reasoning_style")}
            label={t("capabilities.fields.reasoning_style")}
            value={value.reasoning_style}
            options={REASONING_STYLES}
            optionLabel={(style) => t(`capabilities.reasoningStyles.${style}`)}
            unsetLabel={unsetLabel}
            onChange={(next) => set("reasoning_style", next)}
          />
          <OptionalSelectField
            id={id("disabled_thinking_wire")}
            label={t("capabilities.fields.disabled_thinking_wire")}
            value={value.disabled_thinking_wire}
            options={DISABLED_THINKING_WIRES}
            unsetLabel={unsetLabel}
            onChange={(next) => set("disabled_thinking_wire", next)}
          />
          <CapabilityField
            id={id("supported_efforts")}
            label={t("capabilities.fields.supported_efforts")}
            hint={t("capabilities.editor.supportedEffortsHint")}
            className="sm:col-span-2"
          >
            <ListField
              id={id("supported_efforts")}
              value={value.supported_efforts ?? []}
              placeholder="low, medium, high"
              className="font-mono"
              onValueChange={(efforts) => set("supported_efforts", efforts.length > 0 ? efforts : undefined)}
            />
          </CapabilityField>
          <OptionalNumberField
            id={id("budget_min")}
            label={t("capabilities.fields.budget_min")}
            min={0}
            value={value.budget_min}
            onChange={(next) => set("budget_min", next)}
            validity={validity}
          />
          <OptionalNumberField
            id={id("budget_max")}
            label={t("capabilities.fields.budget_max")}
            min={0}
            value={value.budget_max}
            onChange={(next) => set("budget_max", next)}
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
                  value={value.effort_budgets?.[tier]}
                  onChange={(next) => {
                    const tiers = { ...value.effort_budgets };
                    if (next === undefined) delete tiers[tier];
                    else tiers[tier] = next;
                    set("effort_budgets", Object.keys(tiers).length > 0 ? tiers : undefined);
                  }}
                  validity={validity}
                />
              ))}
            </div>
            {effortBudgetsError ? <FieldError>{effortBudgetsError}</FieldError> : null}
          </div>
        </>,
      )}
      {section(
        "sampling",
        t("capabilities.fields.sampling"),
        <>
          <p className="text-xs text-muted-foreground sm:col-span-2">{t("capabilities.fields.samplingHint")}</p>
          <SamplingFields
            idPrefix={id("sampling")}
            value={value.sampling ?? {}}
            unsetLabel={unsetLabel}
            onChange={(sampling) => set("sampling", sampling)}
            validity={validity}
          />
        </>,
      )}
      {section(
        "output",
        t("capabilities.editor.sectionOutput"),
        <>
          <OptionalNumberField
            id={id("default_max_tokens")}
            label={t("capabilities.fields.default_max_tokens")}
            min={1}
            value={value.default_max_tokens}
            onChange={(next) => set("default_max_tokens", next)}
            validity={validity}
          />
          <OptionalSelectField
            id={id("max_tokens_field")}
            label={t("capabilities.fields.max_tokens_field")}
            hint={hint("max_tokens_field")}
            value={value.max_tokens_field}
            options={MAX_TOKENS_FIELDS}
            unsetLabel={unsetLabel}
            onChange={(next) => set("max_tokens_field", next)}
          />
          {flagFields(OUTPUT_FLAGS)}
        </>,
      )}
      {showChatPaths
        ? section(
            "chatPaths",
            t("capabilities.editor.sectionChatPaths"),
            <>
              <p className="text-xs text-muted-foreground sm:col-span-2">{t("capabilities.editor.chatPathsHint")}</p>
              {CHAT_PATH_FIELDS.map((key) => (
                <CommittedTextField
                  key={key}
                  id={id(key)}
                  label={t(`capabilities.fields.${key}`)}
                  value={value[key]}
                  format={formatChatPath}
                  parse={(text) =>
                    CHAT_PATH_PATTERN.test(text) ? { value: text } : { error: t("capabilities.editor.errorChatPath") }
                  }
                  placeholder={CHAT_PATH_PLACEHOLDERS[key]}
                  onChange={(next) => set(key, next)}
                  validity={validity}
                />
              ))}
              <CommittedTextField
                id={id("chat_reasoning_summary_request")}
                label={t("capabilities.fields.chat_reasoning_summary_request")}
                hint={t("capabilities.fields.chat_reasoning_summary_requestHint")}
                className="sm:col-span-2"
                multiline
                value={value.chat_reasoning_summary_request}
                format={JSON.stringify}
                parse={(text) => {
                  const result = parseSummaryRequest(text);
                  if ("value" in result) return result;
                  if (result.error === "reserved") {
                    return { error: t("capabilities.editor.errorRequestReservedKey", { key: result.key }) };
                  }
                  if (result.error === "size") {
                    return { error: t("capabilities.editor.errorRequestSize", { max: SUMMARY_REQUEST_MAX_BYTES }) };
                  }
                  return { error: t(result.error === "json" ? "capabilities.editor.errorJson" : "capabilities.editor.errorJsonObject") };
                }}
                placeholder={SUMMARY_REQUEST_PLACEHOLDER}
                onChange={(next) => set("chat_reasoning_summary_request", next)}
                validity={validity}
              />
            </>,
          )
        : null}
      {section("tools", t("capabilities.editor.sectionTools"), flagFields(TOOL_FLAGS))}
      {section(
        "images",
        t("capabilities.editor.sectionImages"),
        <>
          {flagFields(IMAGE_FLAGS)}
          <CapabilityField
            id={id("image_sizes")}
            label={t("capabilities.fields.image_sizes")}
            hint={t("capabilities.editor.imageSizesHint")}
            className="sm:col-span-2"
          >
            <ListField
              id={id("image_sizes")}
              value={value.image_sizes ?? []}
              placeholder="1K, 2K, 4K"
              className="font-mono"
              onValueChange={(sizes) => set("image_sizes", sizes.length > 0 ? sizes : undefined)}
            />
          </CapabilityField>
        </>,
      )}
    </>
  );
}
