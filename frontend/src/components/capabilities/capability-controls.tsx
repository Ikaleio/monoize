import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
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
import { Textarea } from "@/components/ui/textarea";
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
    <div
      data-capability-field=""
      className={cn("flex min-w-0 flex-col gap-2", className)}
    >
      <Label htmlFor={id}>{label}</Label>
      <div className="flex min-w-0 flex-col gap-2">
        {children}
        {hint ? (
          <p id={`${id}-hint`} className="text-xs text-muted-foreground">
            {hint}
          </p>
        ) : null}
      </div>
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
          aria-describedby={
            error ? `${id}-error` : hint ? `${id}-hint` : undefined
          }
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectGroup>
            <SelectItem value={UNSET}>{unsetLabel}</SelectItem>
            {options.map((option) => (
              <SelectItem key={option} value={option}>
                {optionLabel ? (
                  optionLabel(option)
                ) : (
                  <span className="font-mono">{option}</span>
                )}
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
      optionLabel={(option) =>
        t(option === "on" ? "settings.valueOn" : "settings.valueOff")
      }
      unsetLabel={unsetLabel}
      onChange={(next) =>
        onChange(next === undefined ? undefined : next === "on")
      }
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
export function CommittedTextField<T>({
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
  const formatted = useMemo(
    () => (value === undefined ? "" : format(value)),
    [value, format],
  );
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
        <Textarea
          {...shared}
          rows={3}
          onChange={(event) => setText(event.target.value)}
        />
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
