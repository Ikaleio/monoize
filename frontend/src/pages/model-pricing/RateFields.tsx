import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import type { Medium } from "@/lib/price-sheet";
import { describePath } from "./price-conditions";
import type { Amounts, MediumAmounts } from "./price-form";
import { formatUsdPerM } from "./shared";

/** Problems by the key of a control. The id of the control is the key behind the id of the form. */
export type Errors = Record<string, string>;

interface PriceInputProps {
  id: string;
  label: string;
  value: string;
  error?: string;
  required?: boolean;
  placeholder?: string;
  hint?: string;
  onChange: (value: string) => void;
}

export function PriceInput({
  id,
  label,
  value,
  error,
  required,
  placeholder,
  hint,
  onChange,
}: PriceInputProps) {
  const note = error ? `${id}-error` : hint ? `${id}-hint` : undefined;
  return (
    <div className="min-w-0 space-y-1">
      <Label htmlFor={id} className="text-xs font-normal text-muted-foreground">
        {label}
        {required ? (
          <span aria-hidden="true" className="text-error-foreground">
            {" *"}
          </span>
        ) : null}
      </Label>
      <Input
        id={id}
        inputMode="decimal"
        autoComplete="off"
        className="font-mono"
        value={value}
        placeholder={placeholder}
        aria-required={required || undefined}
        aria-invalid={error ? true : undefined}
        aria-describedby={note}
        onChange={(event) => onChange(event.target.value)}
      />
      {error ? (
        <FieldError id={note}>{error}</FieldError>
      ) : hint ? (
        <p id={note} className="text-xs tabular-nums text-muted-foreground">
          {hint}
        </p>
      ) : null}
    </div>
  );
}

const WRITE = "input.cache.write";
const LIFETIMES = ["5m", "30m", "1h", "12h"].map((ttl) => `${WRITE}.${ttl}`);
const EXPLICIT = "input.cache.explicit.";
const MAIN = ["input.price", "output.price", "input.cache.read"];
const PIECES = ["output.price", "input.price"];

function fieldsOf(
  medium: Medium,
  amounts: Amounts,
  base: Amounts,
  all: boolean,
): string[] {
  // Nothing else has a price of its own for these tokens.
  if (medium !== "text") return MAIN;
  const has = (path: string) => !!amounts[path] || path in base;
  const lifetimes = LIFETIMES.filter(has);
  const isWhole = !!amounts[WRITE] || lifetimes.length === 0;
  const writes = [
    ...(isWhole ? [WRITE] : []),
    ...LIFETIMES.filter(
      (path) =>
        (all && !(isWhole && path === LIFETIMES[0])) ||
        lifetimes.includes(path),
    ),
  ];
  const explicit = Object.keys({ ...base, ...amounts }).filter((path) =>
    path.startsWith(EXPLICIT),
  );
  const reasoning = all || has("output.reasoning") ? ["output.reasoning"] : [];
  return [...MAIN, ...writes, ...explicit, ...reasoning];
}

/** What the gateway charges for a missing price, in the order of preference. */
function fallbacks(path: string): string[] {
  if (path === "output.reasoning") return ["output.price", "input.price"];
  if (path.startsWith(WRITE))
    return [LIFETIMES[0], WRITE, LIFETIMES[1], "input.price"];
  return path === "input.price" ? [] : ["input.price"];
}

interface RateFieldsProps {
  idPrefix: string;
  /** Precedes the key of each field in `errors`. */
  errorPrefix: string;
  medium: Medium;
  amounts: Amounts;
  /** The prices that a rule replaces. Absent for the base prices themselves. */
  base?: MediumAmounts;
  text: Amounts;
  official?: Amounts;
  /** Images by the piece instead of tokens. */
  isPiece?: boolean;
  errors: Errors;
  onChange: (path: string, value: string) => void;
}

export function RateFields({
  idPrefix,
  errorPrefix,
  medium,
  amounts,
  base,
  text,
  official,
  isPiece = false,
  errors,
  onChange,
}: RateFieldsProps) {
  const { t } = useTranslation();
  const [all, setAll] = useState(false);
  const own = base?.[medium] ?? {};
  const fields = isPiece ? PIECES : fieldsOf(medium, amounts, own, all);
  const filled = Object.fromEntries(
    Object.entries(amounts).filter(([, value]) => value.trim()),
  );
  const merged: Amounts = { ...own, ...filled };
  const inherited = (path: string) => {
    if (own[path]) return own[path];
    if (isPiece) return path === "input.price" && !base ? "0" : undefined;
    // Tokens of a medium without a price count as text.
    const isMain = path === "input.price" || path === "output.price";
    if (medium !== "text" && isMain) return text[path] ?? text["input.price"];
    return fallbacks(path)
      .map((other) => (other === path ? "" : merged[other]))
      .find(Boolean);
  };
  return (
    <div className="space-y-2">
      <div className="grid grid-cols-2 items-start gap-x-3 gap-y-2 sm:grid-cols-4">
        {fields.map((path) => {
          const known = official?.[path];
          const isChanged =
            official !== undefined &&
            (known ?? "") !== (amounts[path] ?? "").trim();
          return (
            <PriceInput
              key={path}
              id={`${idPrefix}-${errorPrefix}${path}`}
              label={
                isPiece
                  ? t(`modelPricing.piece.${path.split(".")[0]}`)
                  : describePath(path, t)
              }
              value={amounts[path] ?? ""}
              required={
                !base &&
                (isPiece
                  ? path === "output.price"
                  : medium === "text" && path === "input.price")
              }
              placeholder={inherited(path)}
              error={errors[errorPrefix + path]}
              hint={
                isChanged
                  ? t("modelPricing.officialWas", {
                      price: formatUsdPerM(known),
                    })
                  : undefined
              }
              onChange={(value) => onChange(path, value)}
            />
          );
        })}
      </div>
      {medium === "text" && !all && (
        <Button
          type="button"
          variant="link"
          size="sm"
          className="h-auto p-0 text-xs"
          onClick={() => setAll(true)}
        >
          {t("modelPricing.morePrices")}
        </Button>
      )}
    </div>
  );
}
