import { RowAction } from "@/components/ui/row-action";
import { useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { CalendarClock, Pencil, Plus, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import {
  DataList,
  DataListActions,
  DataListBody,
  DataListCell,
  DataListDetails,
  DataListHead,
  DataListHeader,
  DataListRow,
} from "@/components/ui/data-list";
import { DataTableShell } from "@/components/ui/data-table-shell";
import { StatusBadge } from "@/components/ui/status";
import { PlanLimits, PlanGroups, PlanModels } from "@/components/plan-terms";
import { nanoToUsd, WINDOWS } from "@/lib/plan-limits";
import { AnimatedButton, PageWrapper } from "@/components/ui/motion";
import { QueryError } from "@/components/ui/query-error";
import { PageHeader } from "@/components/ui/page-header";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { EmptyState } from "@/components/ui/empty-state";
import {
  createBillingPlanOptimistic,
  deleteBillingPlanOptimistic,
  updateBillingPlanOptimistic,
  useBillingPlans,
  useDashboardGroups,
  useMarketplaceModels,
} from "@/lib/swr";
import { DashboardApiError, type BillingPlan, type BillingPlanInput } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import {
  BillingPlanDialog,
  type BillingPlanFormErrors,
  type BillingPlanFormState,
} from "./billing-plans/plan-form-dialog";

const NANO_PER_USD = 1_000_000_000n;
const SECONDS_PER_DAY = 86_400;
function usdToNano(value: string): string | null {
  const match = /^(\d+)(?:\.(\d{0,9}))?$/.exec(value.trim());
  if (!match) return null;
  return (BigInt(match[1]) * NANO_PER_USD + BigInt((match[2] ?? "").padEnd(9, "0"))).toString();
}

type WindowKey = (typeof WINDOWS)[number][0];
type FormState = BillingPlanFormState;
type FormErrors = BillingPlanFormErrors;

const emptyForm = (): FormState => ({
  name: "",
  description: "",
  limits: { limit_5h_nano_usd: "", limit_24h_nano_usd: "", limit_7d_nano_usd: "", limit_30d_nano_usd: "" },
  groupIds: [],
  modelLimits: [],
  listed: false,
  prices: [],
});

function formFromPlan(plan: BillingPlan): FormState {
  return {
    name: plan.name,
    description: plan.description,
    limits: {
      limit_5h_nano_usd: nanoToUsd(plan.limit_5h_nano_usd),
      limit_24h_nano_usd: nanoToUsd(plan.limit_24h_nano_usd),
      limit_7d_nano_usd: nanoToUsd(plan.limit_7d_nano_usd),
      limit_30d_nano_usd: nanoToUsd(plan.limit_30d_nano_usd),
    },
    groupIds: plan.group_ids,
    modelLimits: plan.model_limits ?? [],
    listed: plan.listed,
    prices: plan.prices.map((price) => ({
      priceUsd: price.price_usd,
      durationDays: String(price.duration_seconds / SECONDS_PER_DAY),
    })),
  };
}

// Server codes (billing-plan-subscriptions.spec.md BP-A3) mapped to the form area they concern.
const SERVER_ERROR_FIELDS: Record<string, string> = {
  plan_name_exists: "name",
  invalid_plan_name: "name",
  invalid_plan_description: "description",
  invalid_plan_limits: "limits",
  invalid_plan_groups: "groups",
  invalid_plan_prices: "prices",
  invalid_plan_price_duration: "prices",
};

export function BillingPlansPage() {
  const { t } = useTranslation();
  const formId = useId();
  const { data, error, isLoading, isValidating, mutate } = useBillingPlans();
  const { data: groups = [], isLoading: groupsLoading } = useDashboardGroups();
  const {
    data: marketplaceModels,
    error: marketplaceError,
    isLoading: marketplaceLoading,
    mutate: retryMarketplace,
  } = useMarketplaceModels();
  const modelOptions = useMemo(
    () => (marketplaceModels ?? []).map((record) => record.model_id),
    [marketplaceModels],
  );
  const modelProviders = useMemo(
    () =>
      new Map(
        (marketplaceModels ?? []).map((record) => [
          record.model_id,
          record.models_dev_provider ?? null,
        ]),
      ),
    [marketplaceModels],
  );
  const plans = useMemo(() => data ?? [], [data]);
  const [form, setForm] = useState<FormState>(emptyForm);
  const [initialForm, setInitialForm] = useState<FormState>(emptyForm);
  const [errors, setErrors] = useState<FormErrors>({});
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState<BillingPlan | null>(null);
  const [deleting, setDeleting] = useState<BillingPlan | null>(null);
  const [saving, setSaving] = useState(false);
  const dirty = open && JSON.stringify(form) !== JSON.stringify(initialForm);
  const fieldId = (key: string) => `${formId}-${key}`;

  const openForm = (plan: BillingPlan | null) => {
    const next = plan ? formFromPlan(plan) : emptyForm();
    setEditing(plan);
    setForm(next);
    setInitialForm(next);
    setErrors({});
    setOpen(true);
  };

  const patchForm = (patch: Partial<FormState>, clear: string[]) => {
    setForm((previous) => ({ ...previous, ...patch }));
    setErrors((previous) => {
      const next = { ...previous };
      for (const key of clear) delete next[key];
      return next;
    });
  };

  const focusFirstError = (next: FormErrors) => {
    const order = [
      "name",
      "description",
      "limits",
      "groups",
      ...form.prices.flatMap((_, index) => [`price-${index}`, `days-${index}`]),
      "prices",
    ];
    const first = order.find((key) => next[key]);
    if (!first) return;
    const target =
      first === "limits"
        ? fieldId(WINDOWS[0][0])
        : first === "groups"
          ? `${fieldId("groups")}-label`
          : first === "prices"
            ? fieldId("add-price")
            : fieldId(first);
    const element = document.getElementById(target);
    element?.scrollIntoView({ block: "center" });
    element?.focus();
  };

  const buildInput = (): BillingPlanInput | null => {
    const next: FormErrors = {};
    if (!form.name.trim()) next.name = t("billingPlans.nameRequired");
    const limits = {} as Record<WindowKey, string | null>;
    for (const [key] of WINDOWS) {
      const raw = form.limits[key].trim();
      limits[key] = raw ? usdToNano(raw) : null;
      if (raw && (limits[key] === null || limits[key] === "0")) next.limits = t("billingPlans.errorLimitInvalid");
    }
    if (!next.limits && !Object.values(limits).some(Boolean)) next.limits = t("billingPlans.errorLimitRequired");
    if (form.groupIds.length === 0) next.groups = t("billingPlans.errorGroupsRequired");
    const seenDays = new Set<string>();
    form.prices.forEach((price, index) => {
      const nano = usdToNano(price.priceUsd);
      if (nano === null || nano === "0") next[`price-${index}`] = t("billingPlans.errorPrice");
      // BP-D4a: whole days only.
      const days = price.durationDays.trim();
      if (!/^[1-9]\d*$/.test(days) || !Number.isSafeInteger(Number(days) * SECONDS_PER_DAY)) {
        next[`days-${index}`] = t("billingPlans.errorDurationDays");
      } else if (seenDays.has(days)) {
        next[`days-${index}`] = t("billingPlans.errorDurationDuplicate");
      }
      seenDays.add(days);
    });
    if (form.listed && form.prices.length === 0) next.prices = t("billingPlans.errorListedNeedsPrice");
    setErrors(next);
    if (Object.keys(next).length > 0) {
      focusFirstError(next);
      return null;
    }
    return {
      name: form.name.trim(),
      description: form.description.trim(),
      ...limits,
      group_ids: form.groupIds,
      model_limits: form.modelLimits,
      listed: form.listed,
      prices: form.prices.map((price) => ({
        price_usd: price.priceUsd.trim(),
        duration_seconds: Number(price.durationDays.trim()) * SECONDS_PER_DAY,
      })),
    };
  };

  const handleServerError = (saveError: Error) => {
    const field = saveError instanceof DashboardApiError ? SERVER_ERROR_FIELDS[saveError.code] : undefined;
    if (field && saveError instanceof DashboardApiError) {
      const next = { [field]: t(`apiErrors.${saveError.code}`) };
      setErrors(next);
      focusFirstError(next);
      return;
    }
    toastApiError(saveError, t, t(editing ? "billingPlans.updateFailed" : "billingPlans.createFailed"));
  };

  const save = async () => {
    if (saving) return;
    const input = buildInput();
    if (!input) return;
    setSaving(true);
    try {
      if (editing) await updateBillingPlanOptimistic(editing.id, input, plans, handleServerError);
      else await createBillingPlanOptimistic(input, plans, handleServerError);
      toast.success(t(editing ? "billingPlans.updated" : "billingPlans.created"));
      setOpen(false);
    } catch {
      // optimistic helper already rolled back; the error is shown on its field or as a toast
    } finally {
      setSaving(false);
    }
  };

  const confirmDelete = async () => {
    if (!deleting) return;
    await deleteBillingPlanOptimistic(deleting.id, plans, (deleteError) =>
      toastApiError(deleteError, t, t("billingPlans.deleteFailed")),
    ).catch(() => undefined);
  };

  const createButton = (
    <Button onClick={() => openForm(null)}>
      <Plus data-icon="inline-start" aria-hidden="true" />
      {t("billingPlans.create")}
    </Button>
  );

  if (isLoading) {
    return (
      <PageWrapper>
        <TablePageSkeleton rows={3} columns={6} headerActions={1} />
      </PageWrapper>
    );
  }

  return (
    <PageWrapper className="space-y-6">
      <PageHeader title={t("billingPlans.title")} actions={<AnimatedButton>{createButton}</AnimatedButton>} />

      {error ? <QueryError onRetry={mutate} retrying={isValidating} stale={data !== undefined} /> : null}

      {data !== undefined ? (
        <DataTableShell
          toolbar={
            <p className="ml-auto text-sm tabular-nums text-muted-foreground">
              {t("billingPlans.count", { count: plans.length })}
            </p>
          }
          isEmpty={plans.length === 0}
          emptyState={
            <EmptyState
              icon={<CalendarClock className="size-10" aria-hidden="true" />}
              title={t("billingPlans.emptyTitle")}
              description={t("billingPlans.emptyDescription")}
            />
          }
        >
          <DataList columns="minmax(0,1.4fr) 9rem minmax(0,1fr) 9rem 6rem 5rem">
            <DataListHeader>
              <DataListHead>{t("billingPlans.name")}</DataListHead>
              <DataListHead>{t("billingPlans.limits")}</DataListHead>
              <DataListHead>{t("billingPlans.groups")}</DataListHead>
              <DataListHead>{t("billingPlans.prices")}</DataListHead>
              <DataListHead>{t("billingPlans.listedState")}</DataListHead>
              <DataListHead align="end">{t("common.actions")}</DataListHead>
            </DataListHeader>
            <DataListBody aria-label={t("billingPlans.title")}>
              {plans.map((plan) => (
                <DataListRow key={plan.id}>
                  <DataListDetails
                    title={plan.name}
                    subtitle={
                      plan.prices.length
                        ? plan.prices
                            .map((price) =>
                              t("billingPlans.priceOption", {
                                price: "$" + price.price_usd,
                                count: price.duration_seconds / SECONDS_PER_DAY,
                              }),
                            )
                            .join(" · ")
                        : "—"
                    }
                    value={
                      plan.listed ? (
                        <StatusBadge variant="success">{t("billingPlans.listed")}</StatusBadge>
                      ) : (
                        t("billingPlans.unlisted")
                      )
                    }
                  >
                    <DataListCell primary className={plan.description ? undefined : "hidden md:block"}>
                      <p className="hidden truncate font-medium md:block" title={plan.name}>
                        {plan.name}
                      </p>
                      {plan.description ? (
                        <p className="line-clamp-2 text-muted-foreground" title={plan.description}>
                          {plan.description}
                        </p>
                      ) : null}
                    </DataListCell>
                    <DataListCell label={t("billingPlans.limits")}>
                      <PlanLimits plan={plan} />
                    </DataListCell>
                    <DataListCell label={t("billingPlans.groups")}>
                      <div className="flex flex-col items-start gap-1">
                        <PlanGroups plan={plan} />
                        {plan.model_limits?.length > 0 ? (
                          <PlanModels modelLimits={plan.model_limits} />
                        ) : null}
                      </div>
                    </DataListCell>
                    <DataListCell label={t("billingPlans.prices")}>
                      {plan.prices.length > 0 ? (
                        <ul className="tabular-nums">
                          {plan.prices.map((price) => (
                            <li key={price.id}>
                              {t("billingPlans.priceOption", {
                                price: `$${price.price_usd}`,
                                count: price.duration_seconds / SECONDS_PER_DAY,
                              })}
                            </li>
                          ))}
                        </ul>
                      ) : (
                        <span className="text-muted-foreground">—</span>
                      )}
                    </DataListCell>
                    <DataListCell label={t("billingPlans.listedState")}>
                      {plan.listed ? (
                        <StatusBadge variant="success">{t("billingPlans.listed")}</StatusBadge>
                      ) : (
                        <span className="text-muted-foreground">{t("billingPlans.unlisted")}</span>
                      )}
                    </DataListCell>
                    <DataListActions>
                      <RowAction
                        label={t("common.editItem", { name: plan.name })}
                        onClick={() => openForm(plan)}
                      >
                        <Pencil />
                      </RowAction>
                      <RowAction
                        destructive
                        label={t("common.deleteItem", { name: plan.name })}
                        onClick={() => setDeleting(plan)}
                      >
                        <Trash2 />
                      </RowAction>
                    </DataListActions>
                  </DataListDetails>
                </DataListRow>
              ))}
            </DataListBody>
          </DataList>
        </DataTableShell>
      ) : null}

      <BillingPlanDialog
        open={open}
        editing={editing}
        form={form}
        errors={errors}
        dirty={dirty}
        saving={saving}
        groups={groups}
        groupsLoading={groupsLoading}
        modelOptions={modelOptions}
        modelProviders={modelProviders}
        marketplaceLoading={marketplaceLoading}
        marketplaceError={Boolean(marketplaceError)}
        onRetryMarketplace={() => void retryMarketplace()}
        fieldId={fieldId}
        onOpenChange={setOpen}
        onPatchForm={patchForm}
        onRemovePrice={(index) => {
          setForm((previous) => ({
            ...previous,
            prices: previous.prices.filter((_, i) => i !== index),
          }));
          setErrors({});
        }}
        onSave={() => void save()}
      />

      <ConfirmDeleteDialog
        open={deleting !== null}
        onOpenChange={(value) => {
          if (!value) setDeleting(null);
        }}
        title={t("billingPlans.deleteTitle")}
        description={t("billingPlans.deleteDescription", { name: deleting?.name })}
        onConfirm={confirmDelete}
      />
    </PageWrapper>
  );
}
