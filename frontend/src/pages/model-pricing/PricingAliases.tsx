import { useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowRight, Plus, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Card, CardTitle, CardDescription } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { useDraft } from "@/hooks/use-draft";
import { toastApiError } from "@/lib/api-error";
import { patchPricingSettingsOptimistic, useModelPrices } from "@/lib/swr";
import { isPriceRecordComplete } from "./shared";

interface Props {
  aliases: Record<string, string>;
  onDirtyChange: (dirty: boolean) => void;
}

export function PricingAliases({ aliases, onDirtyChange }: Props) {
  const { t } = useTranslation();
  const listId = useId();
  const prices = useModelPrices();
  const [saving, setSaving] = useState(false);
  const draft = useDraft(
    Object.entries(aliases).sort(([a], [b]) => a.localeCompare(b)),
  );
  useEffect(() => onDirtyChange(draft.dirty), [draft.dirty, onDirtyChange]);
  const entries = draft.value.map(([from, to]) => [from.trim(), to.trim()]);
  const sources = new Set(entries.map(([from]) => from));
  const invalid =
    sources.size !== entries.length ||
    entries.some(([from, to]) => !from || !to || sources.has(to));
  const available = new Set(
    prices.data
      ?.filter((r) => r.enabled && isPriceRecordComplete(r))
      .map((r) => r.model_id),
  );
  const save = async () => {
    setSaving(true);
    try {
      await patchPricingSettingsOptimistic({
        pricing_model_aliases: Object.fromEntries(entries),
      });
      draft.reset();
      toast.success(t("modelPricing.saveSuccess"));
    } catch (error) {
      toastApiError(error, t, t("modelPricing.saveFailed"));
    } finally {
      setSaving(false);
    }
  };

  if (prices.isLoading) return <Skeleton className="h-48 w-full" />;

  return (
    <Card className="flex flex-col gap-4 p-4">
      <div className="space-y-1.5">
        <CardTitle>{t("modelPricing.aliases.title")}</CardTitle>
        <CardDescription>{t("modelPricing.aliases.hint")}</CardDescription>
      </div>
      <datalist id={listId}>
        {[...available]
          .filter((id) => !sources.has(id))
          .map((id) => (
            <option key={id} value={id} />
          ))}
      </datalist>
      <fieldset disabled={saving} className="min-w-0 space-y-2">
        <div className="hidden grid-cols-[minmax(0,1fr)_1rem_minmax(0,1fr)_2rem] gap-2 text-xs text-muted-foreground md:grid">
          <span>{t("modelPricing.aliases.model")}</span>
          <span className="col-start-3">
            {t("modelPricing.aliases.target")}
          </span>
        </div>
        {draft.value.map(([from, to], index) => (
          <div
            key={index}
            className="grid grid-cols-[1rem_minmax(0,1fr)_2rem] items-center gap-2 md:grid-cols-[minmax(0,1fr)_1rem_minmax(0,1fr)_2rem] max-md:border-b max-md:pb-2"
          >
            <Input
              className="font-mono text-sm max-md:col-span-2"
              placeholder={t("modelPricing.aliases.model")}
              value={from}
              aria-label={t("modelPricing.aliases.model") + " " + (index + 1)}
              onChange={(event) =>
                draft.update(
                  draft.value.map((row, i) =>
                    i === index ? [event.target.value, to] : row,
                  ),
                )
              }
            />
            <ArrowRight
              className="size-4 text-muted-foreground max-md:col-start-1"
              aria-hidden
            />
            <Input
              className="font-mono text-sm"
              placeholder={t("modelPricing.aliases.target")}
              list={listId}
              value={to}
              aria-label={t("modelPricing.aliases.target") + " " + (index + 1)}
              onChange={(event) =>
                draft.update(
                  draft.value.map((row, i) =>
                    i === index ? [from, event.target.value] : row,
                  ),
                )
              }
            />
            <Button
              variant="ghost"
              size="icon"
              className="size-8 max-md:col-start-3 max-md:row-start-1"
              aria-label={t("common.deleteItem", { name: from })}
              onClick={() =>
                draft.update(draft.value.filter((_, i) => i !== index))
              }
            >
              <Trash2 />
            </Button>
          </div>
        ))}
        {invalid && (
          <p role="alert" className="text-sm text-error-foreground">
            {t("modelPricing.aliases.invalid")}
          </p>
        )}
        {!invalid &&
          prices.data &&
          entries.some(([, to]) => !available.has(to)) && (
            <p className="text-sm text-muted-foreground">
              {t("modelPricing.aliases.missing")}
            </p>
          )}
        <div className="flex flex-wrap gap-2 pt-1">
          <Button
            size="sm"
            variant="outline"
            className="mr-auto"
            onClick={() => draft.update([...draft.value, ["", ""]])}
          >
            <Plus />
            {t("modelPricing.aliases.add")}
          </Button>
          {draft.dirty && (
            <Button size="sm" variant="ghost" onClick={draft.reset}>
              {t("common.cancel")}
            </Button>
          )}
          <Button size="sm" disabled={!draft.dirty || invalid} onClick={save}>
            {saving ? t("common.saving") : t("common.save")}
          </Button>
        </div>
      </fieldset>
    </Card>
  );
}
