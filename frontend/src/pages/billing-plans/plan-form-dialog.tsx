import { Plus, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { GroupMultiSelect } from "@/components/groups/GroupPicker";
import { ModelMultiSelect } from "@/components/models/model-multi-select";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogCancel,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { FieldError } from "@/components/ui/field";
import { SwitchField } from "@/components/ui/form-cards";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import type { BillingPlan, Group } from "@/lib/api";
import { WINDOWS } from "@/lib/plan-limits";

export type WindowKey = (typeof WINDOWS)[number][0];

export type BillingPlanFormState = {
  name: string;
  description: string;
  limits: Record<WindowKey, string>;
  groupIds: string[];
  modelLimits: string[];
  listed: boolean;
  prices: Array<{ priceUsd: string; durationDays: string }>;
};

export type BillingPlanFormErrors = Partial<Record<string, string>>;

function RequiredMark() {
  return (
    <span aria-hidden="true" className="text-error-foreground">
      *
    </span>
  );
}

function PlanLimitsFields({
  form,
  errors,
  fieldId,
  invalidProps,
  errorText,
  onPatch,
}: {
  form: BillingPlanFormState;
  errors: BillingPlanFormErrors;
  fieldId: (key: string) => string;
  invalidProps: (key: string) => Record<string, unknown>;
  errorText: (key: string) => React.ReactNode;
  onPatch: (patch: Partial<BillingPlanFormState>, clearKeys: string[]) => void;
}) {
  const { t } = useTranslation();
  return (
    <>
      <div className="grid gap-2">
        <Label htmlFor={fieldId("name")}>
          {t("billingPlans.name")}
          <RequiredMark />
        </Label>
        <Input
          id={fieldId("name")}
          value={form.name}
          aria-required
          {...invalidProps("name")}
          onChange={(event) => onPatch({ name: event.target.value }, ["name"])}
        />
        {errorText("name")}
      </div>
      <div className="grid gap-2">
        <Label htmlFor={fieldId("description")}>
          {t("billingPlans.planDescription")}
        </Label>
        <Textarea
          id={fieldId("description")}
          value={form.description}
          {...invalidProps("description")}
          onChange={(event) =>
            onPatch({ description: event.target.value }, ["description"])
          }
        />
        {errorText("description")}
      </div>
      <fieldset
        className="grid gap-2"
        aria-describedby={
          errors.limits ? `${fieldId("limits")}-error` : undefined
        }
      >
        <legend className="mb-2 text-sm font-medium leading-none">
          {t("billingPlans.limitsLegend")}
          <RequiredMark />
        </legend>
        <div className="grid grid-cols-2 gap-3">
          {WINDOWS.map(([key, label]) => (
            <div className="grid gap-2" key={key}>
              <Label htmlFor={fieldId(key)}>
                {t("billingPlans.limitWindow", { window: label })}
              </Label>
              <Input
                id={fieldId(key)}
                inputMode="decimal"
                value={form.limits[key]}
                aria-invalid={errors.limits ? true : undefined}
                onChange={(event) =>
                  onPatch(
                    { limits: { ...form.limits, [key]: event.target.value } },
                    ["limits"],
                  )
                }
              />
            </div>
          ))}
        </div>
        {errorText("limits")}
      </fieldset>
    </>
  );
}

function PlanPricesEditor({
  prices,
  fieldId,
  invalidProps,
  errorText,
  onPatch,
  onRemove,
}: {
  prices: BillingPlanFormState["prices"];
  fieldId: (key: string) => string;
  invalidProps: (key: string) => Record<string, unknown>;
  errorText: (key: string) => React.ReactNode;
  onPatch: (patch: Partial<BillingPlanFormState>, clearKeys: string[]) => void;
  onRemove: (index: number) => void;
}) {
  const { t } = useTranslation();
  return (
    <div
      role="group"
      aria-labelledby={`${fieldId("prices")}-label`}
      className="grid gap-2"
    >
      <div className="flex items-center justify-between">
        <Label id={`${fieldId("prices")}-label`}>
          {t("billingPlans.prices")}
        </Label>
        <Button
          id={fieldId("add-price")}
          type="button"
          size="sm"
          variant="outline"
          className="max-md:h-9"
          onClick={() =>
            onPatch(
              { prices: [...prices, { priceUsd: "", durationDays: "30" }] },
              ["prices"],
            )
          }
        >
          <Plus aria-hidden="true" />
          {t("billingPlans.addPrice")}
        </Button>
      </div>
      {prices.length > 0 ? (
        <div
          aria-hidden="true"
          className="grid grid-cols-[1fr_1fr_2.25rem] gap-2 text-sm font-medium leading-none"
        >
          <span>{t("billingPlans.priceUsd")}</span>
          <span>{t("billingPlans.durationDays")}</span>
        </div>
      ) : null}
      {prices.map((price, index) => (
        <div
          key={index}
          className="grid grid-cols-[1fr_1fr_auto] items-start gap-2"
        >
          <div className="grid gap-1">
            <Input
              id={fieldId(`price-${index}`)}
              inputMode="decimal"
              aria-label={t("billingPlans.priceUsdRow", { index: index + 1 })}
              placeholder={t("billingPlans.priceUsd")}
              value={price.priceUsd}
              {...invalidProps(`price-${index}`)}
              onChange={(event) =>
                onPatch(
                  {
                    prices: prices.map((entry, i) =>
                      i === index
                        ? { ...entry, priceUsd: event.target.value }
                        : entry,
                    ),
                  },
                  [`price-${index}`],
                )
              }
            />
            {errorText(`price-${index}`)}
          </div>
          <div className="grid gap-1">
            <Input
              id={fieldId(`days-${index}`)}
              inputMode="numeric"
              aria-label={t("billingPlans.durationDaysRow", {
                index: index + 1,
              })}
              placeholder={t("billingPlans.durationDays")}
              value={price.durationDays}
              {...invalidProps(`days-${index}`)}
              onChange={(event) =>
                onPatch(
                  {
                    prices: prices.map((entry, i) =>
                      i === index
                        ? { ...entry, durationDays: event.target.value }
                        : entry,
                    ),
                  },
                  [`days-${index}`],
                )
              }
            />
            {errorText(`days-${index}`)}
          </div>
          <Button
            type="button"
            size="icon"
            variant="ghost"
            aria-label={t("billingPlans.removePrice", { index: index + 1 })}
            onClick={() => onRemove(index)}
          >
            <Trash2 aria-hidden="true" />
          </Button>
        </div>
      ))}
      {errorText("prices")}
    </div>
  );
}

export interface BillingPlanDialogProps {
  open: boolean;
  editing: BillingPlan | null;
  form: BillingPlanFormState;
  errors: BillingPlanFormErrors;
  dirty: boolean;
  saving: boolean;
  groups: Group[];
  groupsLoading: boolean;
  modelOptions: string[];
  modelProviders: ReadonlyMap<string, string | null>;
  marketplaceLoading: boolean;
  marketplaceError: unknown;
  onRetryMarketplace: () => void;
  fieldId: (key: string) => string;
  onOpenChange: (open: boolean) => void;
  onPatchForm: (
    patch: Partial<BillingPlanFormState>,
    clearKeys: string[],
  ) => void;
  onRemovePrice: (index: number) => void;
  onSave: () => void;
}

export function BillingPlanDialog(props: BillingPlanDialogProps) {
  const { t } = useTranslation();
  const { form, errors, fieldId } = props;
  const errorText = (key: string) =>
    errors[key] ? (
      <FieldError id={`${fieldId(key)}-error`}>{errors[key]}</FieldError>
    ) : null;
  const invalidProps = (key: string) => ({
    "aria-invalid": errors[key] ? true : undefined,
    "aria-describedby": errors[key] ? `${fieldId(key)}-error` : undefined,
  });

  return (
    <Dialog
      open={props.open}
      onOpenChange={(next) => !props.saving && props.onOpenChange(next)}
    >
      <DialogContent
        aria-describedby={undefined}
        dirty={props.dirty}
        className="max-h-[calc(100dvh-2rem)] max-w-2xl overflow-hidden p-0 sm:max-h-[calc(100dvh-3rem)]"
      >
        <form
          noValidate
          className="flex max-h-[inherit] min-h-0 flex-col p-6"
          onSubmit={(event) => {
            event.preventDefault();
            props.onSave();
          }}
        >
          <DialogHeader className="shrink-0">
            <DialogTitle>
              {t(props.editing ? "billingPlans.edit" : "billingPlans.create")}
            </DialogTitle>
          </DialogHeader>
          {/* `relative` holds the hidden input of the switch, which would make the dialog itself scroll. */}
          <div className="relative grid min-h-0 flex-1 grid-cols-1 gap-5 overflow-y-auto scrollbar-gutter-stable py-2 pr-1">
            <PlanLimitsFields
              form={form}
              errors={errors}
              fieldId={fieldId}
              invalidProps={invalidProps}
              errorText={errorText}
              onPatch={props.onPatchForm}
            />
            <div
              role="group"
              aria-labelledby={`${fieldId("groups")}-label`}
              aria-describedby={
                errors.groups ? `${fieldId("groups")}-error` : undefined
              }
              className="grid gap-2"
            >
              <Label id={`${fieldId("groups")}-label`} tabIndex={-1}>
                {t("billingPlans.groups")}
                <RequiredMark />
              </Label>
              <GroupMultiSelect
                value={form.groupIds}
                groups={props.groups}
                loading={props.groupsLoading}
                onChange={(groupIds) =>
                  props.onPatchForm({ groupIds }, ["groups"])
                }
              />
              <p className="text-xs text-muted-foreground">
                {t("billingPlans.groupsAutoGrantHelp")}
              </p>
              {errorText("groups")}
            </div>
            <div className="grid grid-cols-1 gap-2">
              <Label>{t("billingPlans.allowedModels")}</Label>
              <ModelMultiSelect
                value={form.modelLimits}
                options={props.modelOptions}
                modelProviders={props.modelProviders}
                loading={props.marketplaceLoading}
                error={props.marketplaceError}
                onRetry={props.onRetryMarketplace}
                allowCustom
                label={t("billingPlans.allowedModels")}
                onChange={(modelLimits) =>
                  props.onPatchForm({ modelLimits }, [])
                }
              />
              <p className="text-xs text-muted-foreground">
                {t("billingPlans.allowedModelsHelp")}
              </p>
            </div>
            <SwitchField
              id={fieldId("listed")}
              label={t("billingPlans.listed")}
              description={t("billingPlans.listedHelp")}
              checked={form.listed}
              onCheckedChange={(listed) =>
                props.onPatchForm({ listed }, ["prices"])
              }
            />
            <PlanPricesEditor
              prices={form.prices}
              fieldId={fieldId}
              invalidProps={invalidProps}
              errorText={errorText}
              onPatch={props.onPatchForm}
              onRemove={props.onRemovePrice}
            />
          </div>
          <DialogFooter className="shrink-0 pt-4">
            <DialogCancel disabled={props.saving} />
            <Button type="submit" disabled={props.saving}>
              {t(props.saving ? "common.saving" : "common.save")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
