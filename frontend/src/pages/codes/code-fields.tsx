import { useId } from "react";
import { useTranslation } from "react-i18next";
import { GroupMultiSelect } from "@/components/groups/GroupPicker";
import { badgeVariants } from "@/components/ui/badge";
import { Field, FieldDescription, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { QueryError } from "@/components/ui/query-error";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import type { CodeKind, GrantCode } from "@/lib/api-codes";
import { formatPlanDuration } from "@/lib/plan-duration";
import { useBillingPlans, useDashboardGroups } from "@/lib/swr";
import { CodeExpiryField } from "./code-expiry-field";

export interface CodeDraft {
  credit: string;
  plan: string;
  duration: string;
  days: string;
  groups: string[];
  limit: string;
  expiry: string;
  count: string;
  code: string;
  note: string;
}

interface FieldsProps {
  kind: CodeKind;
  form: CodeDraft;
  update: (changes: Partial<CodeDraft>) => void;
}

export function GrantFields({ kind, form, update }: FieldsProps) {
  const { t } = useTranslation();
  const id = useId();
  const groups = useDashboardGroups(kind === "invite");
  return (
    <>
      <Field className="gap-2">
        <FieldLabel htmlFor={`${id}-credit`}>{t("codes.credit")}</FieldLabel>
        <Input
          id={`${id}-credit`}
          name="credit_usd"
          inputMode="decimal"
          placeholder="0.00"
          value={form.credit}
          onChange={(event) => update({ credit: event.target.value })}
        />
      </Field>
      <PlanFields form={form} update={update} />
      {kind === "invite" && (
        <details className="min-w-0 rounded-md border p-3 text-sm">
          <summary className="cursor-pointer rounded-sm font-medium focus-visible:ring-2 focus-visible:ring-ring">
            {t("codes.groups", { count: form.groups.length })}
          </summary>
          <div className="mt-3 space-y-2">
            {groups.error && (
              <QueryError
                onRetry={groups.mutate}
                retrying={groups.isValidating}
                stale={!!groups.data}
              />
            )}
            <GroupMultiSelect
              groups={groups.data ?? []}
              value={form.groups}
              loading={groups.isLoading}
              onChange={(value) => update({ groups: value })}
            />
          </div>
        </details>
      )}
    </>
  );
}

function PlanFields({ form, update }: Pick<FieldsProps, "form" | "update">) {
  const { t } = useTranslation();
  const id = useId();
  const {
    data: plans,
    error,
    isLoading,
    isValidating,
    mutate,
  } = useBillingPlans();
  const selected = plans?.find((plan) => plan.id === form.plan);
  const choosePlan = (value: string) => {
    const plan = plans?.find((entry) => entry.id === value);
    const preset = plan?.prices[0]?.duration_seconds;
    update({
      plan: plan?.id ?? "",
      duration: preset ? String(preset) : "custom",
      days: "",
    });
  };
  return (
    <>
      <Field className="min-w-0 gap-2">
        <FieldLabel htmlFor={id}>{t("codes.plan")}</FieldLabel>
        {error && (
          <QueryError
            onRetry={mutate}
            retrying={isValidating}
            stale={!!plans}
          />
        )}
        {isLoading ? (
          <Skeleton className="h-9 w-full" />
        ) : (
          <Select
            value={form.plan || "none"}
            onValueChange={choosePlan}
            disabled={!plans?.length && !form.plan}
          >
            <SelectTrigger id={id} className="min-w-0">
              <SelectValue />
            </SelectTrigger>
            <SelectContent className="max-w-[var(--radix-select-trigger-width)]">
              <SelectItem value="none">{t("codes.noPlan")}</SelectItem>
              {form.plan && !selected && (
                <SelectItem value={form.plan} disabled>
                  {t("codes.removedPlan")}
                </SelectItem>
              )}
              {plans?.map((plan) => (
                <SelectItem key={plan.id} value={plan.id}>
                  {plan.name}
                  {!plan.listed && (
                    <span
                      className={badgeVariants({
                        variant: "outline",
                        className: "ml-2 align-middle",
                      })}
                    >
                      {t("billingPlans.unlisted")}
                    </span>
                  )}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
        {form.plan && (
          <FieldDescription>{t("codes.planTerms")}</FieldDescription>
        )}
      </Field>
      {selected && selected.prices.length > 0 && (
        <Field className="gap-2">
          <FieldLabel htmlFor={`${id}-duration`}>
            {t("codes.duration")}
          </FieldLabel>
          <Select
            value={form.duration}
            onValueChange={(duration) => update({ duration })}
          >
            <SelectTrigger id={`${id}-duration`}>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {selected.prices.map((price) => (
                <SelectItem
                  key={price.id}
                  value={String(price.duration_seconds)}
                >
                  {formatPlanDuration(price.duration_seconds, t)}
                </SelectItem>
              ))}
              <SelectItem value="custom">{t("codes.customDays")}</SelectItem>
            </SelectContent>
          </Select>
        </Field>
      )}
      {selected && form.duration === "custom" && (
        <Field className="gap-2">
          <FieldLabel htmlFor={`${id}-days`}>
            {t("billingPlans.durationDays")}
          </FieldLabel>
          <Input
            id={`${id}-days`}
            name="plan_duration_seconds"
            type="number"
            inputMode="numeric"
            min={1}
            step={1}
            required
            value={form.days}
            onChange={(event) => update({ days: event.target.value })}
          />
        </Field>
      )}
    </>
  );
}

export function UsageFields({
  kind,
  form,
  update,
  item,
  hasGrant,
  pending,
}: FieldsProps & {
  item?: GrantCode;
  hasGrant: boolean;
  pending: boolean;
}) {
  const { t } = useTranslation();
  const id = useId();
  const isInvite = kind === "invite";
  return (
    <>
      <div className="grid min-w-0 gap-4 sm:grid-cols-[2fr_3fr]">
        <Field className="min-w-0 gap-2">
          <FieldLabel htmlFor={`${id}-limit`}>
            {t(isInvite ? "codes.maxUses" : "codes.maxUsers")}
            {!isInvite && " *"}
          </FieldLabel>
          <Input
            id={`${id}-limit`}
            name={isInvite ? "max_uses" : "max_users"}
            type="number"
            inputMode="numeric"
            min={Math.max(1, item?.used_count ?? 0)}
            required={!isInvite}
            value={form.limit}
            onChange={(event) => update({ limit: event.target.value })}
            aria-describedby={`${id}-limitHelp`}
          />
          <FieldDescription id={`${id}-limitHelp`} aria-live="polite">
            {t(
              !isInvite
                ? "codes.limitHelp"
                : hasGrant && !form.limit
                  ? "codes.unlimitedGrant"
                  : "codes.unlimited",
            )}
          </FieldDescription>
        </Field>
        <CodeExpiryField
          id={`${id}-expiry`}
          value={form.expiry}
          onChange={(expiry) => update({ expiry })}
          disabled={pending}
        />
      </div>
      {!item && (
        <Field className="gap-2">
          <FieldLabel htmlFor={`${id}-count`}>{t("codes.count")}</FieldLabel>
          <Input
            id={`${id}-count`}
            type="number"
            inputMode="numeric"
            name="count"
            required
            min={1}
            max={1000}
            value={form.count}
            disabled={!!form.code.trim()}
            onChange={(event) => update({ count: event.target.value })}
          />
          {Number(form.count) > 1 && (
            <FieldDescription>
              {t("codes.batchHint", { count: Number(form.count) })}
            </FieldDescription>
          )}
        </Field>
      )}
      {!item && Number(form.count) === 1 && (
        <Field className="gap-2">
          <FieldLabel htmlFor={`${id}-code`}>
            {t("codes.customCode")}
          </FieldLabel>
          <Input
            id={`${id}-code`}
            name="code"
            autoComplete="off"
            autoCapitalize="characters"
            spellCheck={false}
            className="font-mono"
            value={form.code}
            onChange={(event) => update({ code: event.target.value })}
          />
          <FieldDescription>{t("codes.customHint")}</FieldDescription>
        </Field>
      )}
      <Field className="gap-2">
        <FieldLabel htmlFor={`${id}-note`}>{t("codes.note")}</FieldLabel>
        <Input
          id={`${id}-note`}
          name="note"
          value={form.note}
          onChange={(event) => update({ note: event.target.value })}
        />
      </Field>
    </>
  );
}
