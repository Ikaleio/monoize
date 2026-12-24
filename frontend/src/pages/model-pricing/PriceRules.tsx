import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Minus, Plus, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { SegmentedControl } from "@/components/ui/segmented-control";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { MEDIA } from "@/lib/price-sheet";
import {
  NEW_TERMS,
  QUALITIES,
  RESOLUTIONS,
  TERMS,
  TERMS_OF,
  TIERS,
  describeCondition,
  describePath,
  isIrrelevant,
  localTime,
  readTerms,
  writeTerms,
  type TermName,
  type Terms,
} from "./price-conditions";
import { newRule, type MediumAmounts, type PriceRule } from "./price-form";
import { PriceInput, RateFields, type Errors } from "./RateFields";

type RuleMode = keyof typeof TERMS_OF;

interface RuleProps {
  idPrefix: string;
  mode: RuleMode;
  rule: PriceRule;
  base: MediumAmounts;
  errors: Errors;
  onChange: (rule: PriceRule) => void;
}

interface TermProps {
  id: string;
  terms: Terms;
  error?: string;
  onChange: (patch: Partial<Terms>) => void;
}

function describedBy(id: string, error?: string) {
  return {
    id,
    "aria-invalid": error ? true : undefined,
    "aria-describedby": error ? `${id}-error` : undefined,
  };
}

function ContextTerm({ id, terms, error, onChange }: TermProps) {
  const { t } = useTranslation();
  const { operator, tokens } = terms.context!;
  return (
    <>
      <label htmlFor={id}>
        {t(`modelPricing.conditions.label_${operator}`)}
      </label>
      <Input
        {...describedBy(id, error)}
        className="h-8 w-28 font-mono"
        inputMode="numeric"
        autoComplete="off"
        value={tokens || ""}
        placeholder="200000"
        onChange={({ target }) =>
          onChange({
            context: {
              operator,
              tokens: Number(target.value.replace(/\D/g, "").slice(0, 9)),
            },
          })
        }
      />
      Token
    </>
  );
}

const CHOICES = { quality: QUALITIES, resolution: RESOLUTIONS, tier: TIERS };

function ChoiceTerm({
  name,
  id,
  terms,
  onChange,
}: TermProps & { name: keyof typeof CHOICES }) {
  const { t } = useTranslation();
  const value = terms[name]!;
  const describe = (each: string) =>
    name === "tier"
      ? describeCondition({ service_tier: { equals: each } }, t)
      : each;
  // Price lists spell some of them in capitals.
  const known = (CHOICES[name] as readonly string[]).filter(
    (each) => each !== value.toLowerCase(),
  );
  return (
    <>
      <label htmlFor={id}>{t(`modelPricing.conditions.add_${name}`)}</label>
      <Select
        value={value}
        onValueChange={(next) => onChange({ [name]: next })}
      >
        <SelectTrigger id={id} className="h-8 w-36">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {[value, ...known].sort().map((each) => (
            <SelectItem key={each} value={each}>
              {describe(each)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </>
  );
}

function HoursTerm({ id, terms, error, onChange }: TermProps) {
  const { t } = useTranslation();
  const hours = terms.hours!;
  const set = (patch: Partial<typeof hours>) =>
    onChange({ hours: { ...hours, ...patch } });
  const time = "h-8 w-28 font-mono";
  return (
    <>
      <Input
        {...describedBy(id, error)}
        type="time"
        className={time}
        value={hours.from}
        aria-label={t("modelPricing.conditions.from")}
        onChange={({ target }) => target.value && set({ from: target.value })}
      />
      –
      <Input
        type="time"
        className={time}
        value={hours.to}
        aria-label={t("modelPricing.conditions.to")}
        onChange={({ target }) => target.value && set({ to: target.value })}
      />
      UTC
      <label className="flex items-center gap-1.5">
        <Checkbox
          checked={hours.weekdays}
          onCheckedChange={(checked) => set({ weekdays: checked === true })}
        />
        {t("modelPricing.conditions.weekdays")}
      </label>
      <p className="basis-full text-xs text-muted-foreground">
        {t("modelPricing.conditions.local", {
          from: localTime(hours.from),
          to: localTime(hours.to),
        })}
      </p>
    </>
  );
}

function Term({ name, ...props }: TermProps & { name: TermName }) {
  if (name === "context") return <ContextTerm {...props} />;
  if (name === "hours") return <HoursTerm {...props} />;
  return <ChoiceTerm name={name} {...props} />;
}

/** All conditions of a rule. */
function Conditions({
  idPrefix,
  mode,
  rule,
  errors,
  onChange,
}: Omit<RuleProps, "base">) {
  const { t } = useTranslation();
  const terms = readTerms(rule.when);
  const set = (patch: Partial<Terms>) =>
    onChange({ ...rule, when: writeTerms({ ...terms, ...patch }) });
  const shown = TERMS.filter((name) => terms[name]);
  const missing = TERMS_OF[mode].filter((name) => !terms[name]);
  const rest = describeCondition(terms.rest, t);
  return (
    <div className="flex min-h-8 min-w-0 flex-wrap items-center gap-x-4 gap-y-2 max-sm:order-last max-sm:basis-full sm:flex-1">
      {rest && <p className="text-sm font-medium">{rest}</p>}
      {shown.map((name) => {
        const id = `${idPrefix}-rule-${rule.id}.${name}`;
        const error = errors[`rule-${rule.id}.${name}`];
        const label = t(`modelPricing.conditions.add_${name}`);
        return (
          <div key={name} className="flex flex-wrap items-center gap-2 text-sm">
            <Term
              name={name}
              id={id}
              terms={terms}
              error={error}
              onChange={set}
            />
            {(rest || shown.length > 1) && (
              <Button
                type="button"
                variant="ghost"
                size="icon"
                className="order-first size-7 text-muted-foreground"
                aria-label={t("modelPricing.conditions.remove", {
                  name: label,
                })}
                onClick={() => set({ [name]: undefined })}
              >
                <Minus />
              </Button>
            )}
            {error && (
              <FieldError id={`${id}-error`} className="basis-full">
                {error}
              </FieldError>
            )}
          </div>
        );
      })}
      {rule.search === undefined && missing.length > 0 && (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              type="button"
              variant="link"
              size="sm"
              className="h-auto gap-1 p-0 text-xs"
            >
              <Plus aria-hidden="true" />
              {t("modelPricing.conditions.add")}
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start">
            {missing.map((name) => (
              <DropdownMenuItem
                key={name}
                onSelect={() => set({ [name]: NEW_TERMS[name] })}
              >
                {t(`modelPricing.conditions.add_${name}`)}
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      )}
    </div>
  );
}

function FactorFields({ idPrefix, rule, base, errors, onChange }: RuleProps) {
  const { t } = useTranslation();
  const [isSplit, setIsSplit] = useState(false);
  const paths = Object.keys(rule.factors);
  const media = MEDIA.filter((medium) => base[medium]);
  // One number is enough while all of them agree.
  const isEven = !isSplit && new Set(Object.values(rule.factors)).size === 1;
  const shown = isEven ? paths.slice(0, 1) : paths;
  const isWhole = paths[0] === "*" || paths[0] === "";
  const scope = [...new Set(paths.map((path) => describePath(path, t)))].join(
    t("modelPricing.conditions.and"),
  );
  const split = () => {
    setIsSplit(true);
    if (isWhole)
      onChange({
        ...rule,
        factors: Object.fromEntries(
          media.map((medium) => [medium, rule.factors[paths[0]]]),
        ),
      });
  };
  return (
    <div className="space-y-2">
      <div className="grid grid-cols-2 items-start gap-3 sm:grid-cols-4">
        {shown.map((path) => (
          <PriceInput
            key={path}
            id={`${idPrefix}-rule-${rule.id}.factor.${path}`}
            label={isEven ? t("modelPricing.factor") : describePath(path, t)}
            value={rule.factors[path]}
            placeholder="1.5"
            required
            error={errors[`rule-${rule.id}.factor.${path}`]}
            hint={
              isEven && !isWhole
                ? t("modelPricing.factorScope", { scope })
                : undefined
            }
            onChange={(value) =>
              onChange({
                ...rule,
                factors: isEven
                  ? Object.fromEntries(paths.map((each) => [each, value]))
                  : { ...rule.factors, [path]: value },
              })
            }
          />
        ))}
      </div>
      {isEven && (isWhole ? media : paths).length > 1 && (
        <Button
          type="button"
          variant="link"
          size="sm"
          className="h-auto p-0 text-xs"
          onClick={split}
        >
          {t("modelPricing.splitFactor")}
        </Button>
      )}
    </div>
  );
}

function RulePrices({
  idPrefix,
  mode,
  rule,
  base,
  errors,
  onChange,
}: RuleProps) {
  const { t } = useTranslation();
  const media = MEDIA.filter((medium) => base[medium]);
  if (rule.search !== undefined)
    return (
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        <PriceInput
          id={`${idPrefix}-rule-${rule.id}.search`}
          label={t("modelPricing.searchPrice")}
          value={rule.search}
          error={errors[`rule-${rule.id}.search`]}
          onChange={(search) => onChange({ ...rule, search })}
        />
      </div>
    );
  return media.map((medium) => (
    <div key={medium} className="space-y-1.5">
      {media.length > 1 && (
        <p className="text-xs font-medium">{describePath(medium, t)}</p>
      )}
      <RateFields
        idPrefix={idPrefix}
        errorPrefix={`rule-${rule.id}.${medium}.`}
        medium={medium}
        amounts={rule.prices[medium] ?? {}}
        base={base}
        text={{ ...base.text, ...rule.prices.text }}
        isPiece={mode === "per_image"}
        errors={errors}
        onChange={(path, value) =>
          onChange({
            ...rule,
            prices: {
              ...rule.prices,
              [medium]: { ...rule.prices[medium], [path]: value },
            },
          })
        }
      />
    </div>
  ));
}

function RuleCard({
  onRemove,
  ...props
}: RuleProps & { onRemove: () => void }) {
  const { t } = useTranslation();
  const { rule, onChange, errors, idPrefix } = props;
  const empty = errors[`rule-${rule.id}`];
  return (
    <li
      id={`${idPrefix}-rule-${rule.id}`}
      tabIndex={-1}
      className="space-y-3 rounded-lg border p-3 outline-none"
    >
      <div className="flex items-start justify-between gap-2">
        <div className="flex min-w-0 flex-1 flex-wrap items-start justify-between gap-2">
          <Conditions {...props} />
          {rule.search === undefined && (
            <SegmentedControl
              ariaLabel={t("modelPricing.ruleKind")}
              options={["factors", "prices"]}
              value={rule.kind}
              label={(kind) =>
                t(
                  kind === "factors"
                    ? "modelPricing.kindFactor"
                    : "modelPricing.kindPrices",
                )
              }
              onChange={(kind) => onChange({ ...rule, kind })}
              className="[&>button]:h-8"
            />
          )}
        </div>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          className="size-8 shrink-0"
          aria-label={t("common.deleteItem", {
            name: describeCondition(rule.when, t),
          })}
          onClick={onRemove}
        >
          <X />
        </Button>
      </div>
      {rule.kind === "factors" ? (
        <FactorFields {...props} />
      ) : (
        <RulePrices {...props} />
      )}
      {empty && <FieldError>{empty}</FieldError>}
    </li>
  );
}

interface PriceRulesProps {
  idPrefix: string;
  mode: RuleMode;
  rules: PriceRule[];
  base: MediumAmounts;
  errors: Errors;
  onChange: (rules: PriceRule[]) => void;
}

export function PriceRules({ rules, onChange, ...rest }: PriceRulesProps) {
  const { t } = useTranslation();
  const shown = rules.filter((rule) => !isIrrelevant(rule.when));
  const add = (name: TermName) => {
    const when = writeTerms({ [name]: NEW_TERMS[name], rest: {} });
    // Price lists give tiers and hours a multiplier, and everything else prices of its own.
    const kind = name === "tier" || name === "hours" ? "factors" : "prices";
    onChange([...rules, newRule(when, kind)]);
  };
  return (
    <section className="space-y-2">
      <h3 className="text-sm font-medium">{t("modelPricing.rules")}</h3>
      <p className="text-xs text-muted-foreground">
        {t("modelPricing.rulesHint")}
      </p>
      {shown.length > 0 && (
        <ul className="space-y-2">
          {shown.map((rule) => (
            <RuleCard
              key={rule.id}
              {...rest}
              rule={rule}
              onChange={(next) =>
                onChange(
                  rules.map((each) => (each.id === rule.id ? next : each)),
                )
              }
              onRemove={() =>
                onChange(rules.filter((each) => each.id !== rule.id))
              }
            />
          ))}
        </ul>
      )}
      <div className="flex flex-wrap gap-2">
        {TERMS_OF[rest.mode].map((name) => (
          <Button
            key={name}
            type="button"
            variant="outline"
            size="sm"
            onClick={() => add(name)}
          >
            <Plus aria-hidden="true" />
            {t(`modelPricing.conditions.add_${name}`)}
          </Button>
        ))}
      </div>
    </section>
  );
}
