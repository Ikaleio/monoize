import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Label } from "@/components/ui/label";
import { NumberField } from "@/components/ui/number-field";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { DialectCapabilitiesOverride, SamplingConstraints } from "@/lib/api";
import { MAX_TOKENS_FIELDS } from "@/lib/capabilities";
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
      {hint ? <p className="text-xs text-muted-foreground">{hint}</p> : null}
    </div>
  );
}

/** Select whose first item leaves the value unset. Options render as mono wire values by default. */
export function OptionalSelectField<T extends string>({
  id,
  label,
  hint,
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
        <SelectTrigger id={id}>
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
    </CapabilityField>
  );
}

const ON_OFF = ["on", "off"] as const;

export function TriStateField({
  id,
  label,
  hint,
  className,
  value,
  unsetLabel,
  onChange,
}: {
  id: string;
  label: string;
  hint?: ReactNode;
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

/** Channel-level dialect overrides as fields of a two-column grid. */
export function DialectOverrideFields({
  idPrefix,
  value,
  onChange,
  validity,
}: {
  idPrefix: string;
  value: DialectCapabilitiesOverride;
  onChange: (value: DialectCapabilitiesOverride) => void;
  validity?: ValidityTracker;
}) {
  const { t } = useTranslation();
  const unsetLabel = t("capabilities.fields.modelDefault");
  return (
    <>
      <TriStateField
        id={`${idPrefix}-stream_options_include_usage`}
        label={t("capabilities.fields.stream_options_include_usage")}
        hint={t("capabilities.fields.stream_options_include_usageHint")}
        value={value.stream_options_include_usage}
        unsetLabel={unsetLabel}
        onChange={(next) => onChange({ ...value, stream_options_include_usage: next })}
      />
      <OptionalSelectField
        id={`${idPrefix}-max_tokens_field`}
        label={t("capabilities.fields.max_tokens_field")}
        hint={t("capabilities.fields.max_tokens_fieldHint")}
        value={value.max_tokens_field}
        options={MAX_TOKENS_FIELDS}
        unsetLabel={unsetLabel}
        onChange={(next) => onChange({ ...value, max_tokens_field: next })}
      />
      <TriStateField
        id={`${idPrefix}-chat_reasoning_details`}
        label={t("capabilities.fields.chat_reasoning_details")}
        hint={t("capabilities.fields.chat_reasoning_detailsHint")}
        value={value.chat_reasoning_details}
        unsetLabel={unsetLabel}
        onChange={(next) => onChange({ ...value, chat_reasoning_details: next })}
      />
      <TriStateField
        id={`${idPrefix}-supports_explicit_cache_breakpoints`}
        label={t("capabilities.fields.supports_explicit_cache_breakpoints")}
        hint={t("capabilities.fields.supports_explicit_cache_breakpointsHint")}
        value={value.supports_explicit_cache_breakpoints}
        unsetLabel={unsetLabel}
        onChange={(next) => onChange({ ...value, supports_explicit_cache_breakpoints: next })}
      />
      <div className="flex flex-col gap-1 sm:col-span-2">
        <p className="text-sm font-medium">{t("capabilities.fields.sampling")}</p>
        <p className="text-xs text-muted-foreground">{t("capabilities.fields.samplingHint")}</p>
      </div>
      <SamplingFields
        idPrefix={`${idPrefix}-sampling`}
        value={value.sampling ?? {}}
        unsetLabel={unsetLabel}
        onChange={(sampling) => onChange({ ...value, sampling })}
        validity={validity}
      />
    </>
  );
}
