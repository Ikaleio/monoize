import { useEffect, useMemo, useState, type ComponentProps } from "react";
import { useTranslation } from "react-i18next";
import { Hammer, Plus, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { FieldError } from "@/components/ui/field";
import { SettingsSaveBar } from "@/components/settings/settings-save-bar";
import { useDraft } from "@/hooks/use-draft";
import { toastApiError } from "@/lib/api-error";
import { EmptyState } from "@/components/ui/empty-state";
import { QueryError } from "@/components/ui/query-error";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { DataTableShell } from "@/components/ui/data-table-shell";
import {
  DataList,
  DataListActions,
  DataListBody,
  DataListCell,
  DataListHead,
  DataListHeader,
  DataListRow,
} from "@/components/ui/data-list";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import type { ToolPriceEntry, ToolPriceUnit } from "@/lib/api";
import { patchPricingSettingsOptimistic, useSettings } from "@/lib/swr";
import { cn } from "@/lib/utils";
import { isValidUsdDecimal } from "./shared";

interface ToolPriceRow {
  usageClass: string;
  usd: string;
  per: ToolPriceUnit;
  minimumUnits: string;
}

const UNITS: ToolPriceUnit[] = ["1k_calls", "minute", "session"];

/** The label stands above the control, and the controls of one price share a line. */
const PHONE_FIELD =
  "max-md:flex-1 max-md:flex-col max-md:items-stretch max-md:justify-start max-md:gap-1 max-md:[&>div]:text-start max-md:[&>span]:truncate max-md:[&>span]:text-xs";

function rowsFromSettings(toolPrices: Record<string, ToolPriceEntry>): ToolPriceRow[] {
  return Object.entries(toolPrices)
    .map(([usageClass, entry]): ToolPriceRow => {
      if (typeof entry === "number" || typeof entry === "string") {
        return { usageClass, usd: String(entry), per: "1k_calls", minimumUnits: "" };
      }
      return {
        usageClass,
        usd: String(entry.usd),
        per: entry.per,
        minimumUnits: entry.minimum_units != null ? String(entry.minimum_units) : "",
      };
    })
    .sort((a, b) => a.usageClass.localeCompare(b.usageClass));
}

function rowsToToolPrices(rows: ToolPriceRow[]): Record<string, ToolPriceEntry> {
  const result: Record<string, ToolPriceEntry> = {};
  for (const row of rows) {
    const usd = row.usd.trim();
    // Plain string keeps the new-api-compatible shorthand for 1k_calls rows
    // without a minimum (model-pricing.spec.md tool_prices schema).
    if (row.per === "1k_calls") {
      result[row.usageClass.trim()] = usd;
    } else {
      result[row.usageClass.trim()] = {
        usd,
        per: row.per,
        ...(row.minimumUnits.trim() ? { minimum_units: Number.parseInt(row.minimumUnits.trim(), 10) } : {}),
      };
    }
  }
  return result;
}

const UNIT_LABEL_KEYS: Record<ToolPriceUnit, string> = {
  "1k_calls": "modelPricing.toolPrices.unitCalls",
  minute: "modelPricing.toolPrices.unitMinute",
  session: "modelPricing.toolPrices.unitSession",
};

function UnitSelect({
  value,
  disabled,
  label,
  onChange,
}: {
  value: ToolPriceUnit;
  disabled: boolean;
  label: string;
  onChange: (value: ToolPriceUnit) => void;
}) {
  const { t } = useTranslation();
  return (
    <Select value={value} disabled={disabled} onValueChange={(next) => onChange(next as ToolPriceUnit)}>
      <SelectTrigger className="max-md:px-2" aria-label={label}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {UNITS.map((unit) => (
          <SelectItem key={unit} value={unit}>
            {t(UNIT_LABEL_KEYS[unit])}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

export function ToolPricesTab({ onDirtyChange }: { onDirtyChange: (dirty: boolean) => void }) {
  const { t } = useTranslation();
  const { data: settings, error, isLoading, isValidating, mutate } = useSettings();
  const source = useMemo(() => rowsFromSettings(settings?.tool_prices ?? {}), [settings]);
  const {
    value: rows,
    update,
    dirty,
    reset,
  } = useDraft(source, (values) =>
    values.map(({ usageClass, per, usd, minimumUnits }) => [
      usageClass.trim(),
      per,
      usd.trim(),
      minimumUnits.trim(),
    ]),
  );
  const [saving, setSaving] = useState(false);
  // Errors keyed by `${rowIndex}:${column}`.
  const [errors, setErrors] = useState<Record<string, string>>({});
  useEffect(() => onDirtyChange(dirty), [dirty, onDirtyChange]);

  const updateRows = (next: ToolPriceRow[]) => {
    update(next);
    setErrors({});
  };

  const discard = () => {
    reset();
    setErrors({});
  };

  const validate = (): Record<string, string> => {
    const next: Record<string, string> = {};
    const seen = new Set<string>();
    rows.forEach((row, index) => {
      const usageClass = row.usageClass.trim();
      if (!usageClass) {
        next[`${index}:class`] = t("modelPricing.toolPrices.errorClass");
      } else if (seen.has(usageClass)) {
        next[`${index}:class`] = t("modelPricing.toolPrices.errorDuplicate", { class: usageClass });
      }
      seen.add(usageClass);
      if (!isValidUsdDecimal(row.usd.trim())) {
        next[`${index}:usd`] = t("modelPricing.toolPrices.errorPrice");
      }
      if (
        row.minimumUnits.trim() &&
        (!/^\d+$/.test(row.minimumUnits.trim()) || Number.parseInt(row.minimumUnits.trim(), 10) < 1)
      ) {
        next[`${index}:minimum`] = t("modelPricing.toolPrices.errorMinimum");
      }
    });
    return next;
  };

  const save = async () => {
    if (!settings) return;
    const nextErrors = validate();
    setErrors(nextErrors);
    const firstInvalid = Object.keys(nextErrors)[0];
    if (firstInvalid) {
      document.getElementById(`tool-price-${firstInvalid.replace(":", "-")}`)?.focus();
      return;
    }
    setSaving(true);
    try {
      await patchPricingSettingsOptimistic({ tool_prices: rowsToToolPrices(rows) }, (saveError) =>
        toastApiError(saveError, t, t("modelPricing.toolPrices.saveFailed")),
      );
      reset();
      toast.success(t("modelPricing.toolPrices.saveSuccess"));
    } catch {
      return;
    } finally {
      setSaving(false);
    }
  };

  if (settings === undefined) {
    return isLoading ? (
      <TablePageSkeleton showHeader={false} />
    ) : (
      <QueryError onRetry={() => mutate()} retrying={isValidating} />
    );
  }

  const cellInput = (
    index: number,
    column: "class" | "usd" | "minimum",
    label: string,
    props: ComponentProps<typeof Input>,
  ) => {
    const key = `${index}:${column}`;
    const inputId = `tool-price-${index}-${column}`;
    return (
      <>
        <Input
          {...props}
          disabled={saving}
          id={inputId}
          aria-label={`${label} ${index + 1}`}
          aria-invalid={errors[key] ? true : undefined}
          aria-describedby={errors[key] ? `${inputId}-error` : undefined}
        />
        {errors[key] ? (
          <FieldError id={`${inputId}-error`} className="mt-1">
            {errors[key]}
          </FieldError>
        ) : null}
      </>
    );
  };

  const emptyRow: ToolPriceRow = { usageClass: "", usd: "", per: "1k_calls", minimumUnits: "" };

  return (
    <div className="space-y-6">
      {error ? <QueryError onRetry={() => mutate()} retrying={isValidating} stale={true} /> : null}
      <DataTableShell
        toolbar={
          <Button
            variant="outline"
            className="ml-auto"
            disabled={saving}
            onClick={() => updateRows([...rows, emptyRow])}
          >
            <Plus aria-hidden="true" />
            {t("modelPricing.toolPrices.addRow")}
          </Button>
        }
        isEmpty={rows.length === 0}
        emptyState={
          <EmptyState
            icon={<Hammer className="size-10" aria-hidden="true" />}
            title={t("modelPricing.toolPrices.empty")}
            description={t("modelPricing.toolPrices.emptyDesc")}
          />
        }
      >
        <DataList columns="minmax(0,1fr) 11rem 10rem 9rem 2.5rem">
          <DataListHeader>
            <DataListHead>{t("modelPricing.toolPrices.usageClass")}</DataListHead>
            <DataListHead>{t("modelPricing.toolPrices.price")}</DataListHead>
            <DataListHead>{t("modelPricing.toolPrices.unit")}</DataListHead>
            <DataListHead>{t("modelPricing.toolPrices.minimumUnits")}</DataListHead>
            <DataListHead align="end">{t("common.actions")}</DataListHead>
          </DataListHeader>
          <DataListBody>
            {rows.map((row, index) => {
              const change = (patch: Partial<ToolPriceRow>) =>
                updateRows(rows.map((item, i) => (i === index ? { ...item, ...patch } : item)));
              const name = t("modelPricing.toolPrices.usageClass");
              const price = t("modelPricing.toolPrices.price");
              const unit = t("modelPricing.toolPrices.unit");
              const minimum = t("modelPricing.toolPrices.minimumUnits");
              return (
                <DataListRow key={index} className="max-md:flex max-md:flex-wrap max-md:gap-2 max-md:px-3 max-md:py-2">
                  {/* The width leaves room for the delete button only, so the other fields start a new line. */}
                  <DataListCell primary className="max-md:basis-[calc(100%-3.25rem)]">
                    {cellInput(index, "class", name, {
                      value: row.usageClass,
                      placeholder: "web_search",
                      className: "font-mono",
                      onChange: (event) => change({ usageClass: event.target.value }),
                    })}
                  </DataListCell>
                  <DataListCell label={price} className={cn(PHONE_FIELD, "max-md:flex-none max-md:basis-28")}>
                    {cellInput(index, "usd", price, {
                      inputMode: "decimal",
                      value: row.usd,
                      placeholder: "0.01",
                      className: "font-mono max-md:px-2",
                      onChange: (event) => change({ usd: event.target.value }),
                    })}
                  </DataListCell>
                  <DataListCell label={unit} className={cn(PHONE_FIELD, "max-md:flex-auto")}>
                    <UnitSelect
                      value={row.per}
                      disabled={saving}
                      label={`${unit} ${index + 1}`}
                      onChange={(per) =>
                        change({ per, ...(per === "1k_calls" ? { minimumUnits: "" } : {}) })
                      }
                    />
                  </DataListCell>
                  <DataListCell
                    label={minimum}
                    className={cn(PHONE_FIELD, "max-md:basis-16", row.per === "1k_calls" && "max-md:hidden")}
                  >
                    {row.per === "1k_calls"
                      ? "—"
                      : cellInput(index, "minimum", minimum, {
                          inputMode: "numeric",
                          value: row.minimumUnits,
                          placeholder: "1",
                          className: "font-mono",
                          onChange: (event) => change({ minimumUnits: event.target.value }),
                        })}
                  </DataListCell>
                  <DataListActions className="max-md:order-first">
                    <Button
                      variant="ghost"
                      size="icon"
                      className="max-md:size-11"
                      disabled={saving}
                      aria-label={t("common.deleteItem", {
                        name: row.usageClass.trim() || `${name} ${index + 1}`,
                      })}
                      onClick={() => updateRows(rows.filter((_, i) => i !== index))}
                    >
                      <Trash2 className="text-error-foreground" />
                    </Button>
                  </DataListActions>
                </DataListRow>
              );
            })}
          </DataListBody>
        </DataList>
      </DataTableShell>
      <SettingsSaveBar open={dirty || saving} saving={saving} onDiscard={discard} onSave={() => void save()} />
    </div>
  );
}
