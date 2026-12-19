import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Virtuoso } from "react-virtuoso";
import { GroupsBadge } from "@/components/GroupsBadge";
import { ModelBadge } from "@/components/ModelBadge";
import { Badge } from "@/components/ui/badge";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import type { BillingPlan } from "@/lib/api";
import { WINDOWS, nanoToUsd } from "@/lib/plan-limits";
import { useMarketplaceModels } from "@/lib/swr";

type PlanProps = { plan: BillingPlan };

export function PlanLimits({
  plan,
  inline = false,
}: PlanProps & { inline?: boolean }) {
  return (
    <dl
      className={
        inline ? "flex flex-wrap gap-x-4 gap-y-1" : "grid gap-y-0.5 text-start"
      }
    >
      {WINDOWS.filter(([key]) => plan[key]).map(([key, label]) => (
        <div key={key} className="flex gap-2">
          <dt className="w-7 text-muted-foreground">{label}</dt>
          <dd className="tabular-nums">${nanoToUsd(plan[key])}</dd>
        </div>
      ))}
    </dl>
  );
}

export function PlanGroups({ plan }: PlanProps) {
  const { t } = useTranslation();
  return plan.group_ids.length ? (
    <GroupsBadge groupIds={plan.group_ids} />
  ) : (
    <span className="text-muted-foreground">
      {t("billingPlans.groupsUnrestricted")}
    </span>
  );
}

/** Compact model allowlist badge for billing plans; clicking opens a popover with ModelBadge icons. */
export function PlanModels({ modelLimits }: { modelLimits: string[] }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const { data: marketplaceModels } = useMarketplaceModels();
  const providerByModel = useMemo(
    () =>
      new Map(
        (marketplaceModels ?? []).map((record) => [
          record.model_id,
          record.models_dev_provider,
        ]),
      ),
    [marketplaceModels],
  );

  if (!modelLimits || modelLimits.length === 0) {
    return (
      <span className="text-xs text-muted-foreground">
        {t("billingPlans.modelsUnrestricted")}
      </span>
    );
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          onClick={(event) => event.stopPropagation()}
          className="inline-flex items-center rounded-md focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          <Badge variant="outline" className="text-xs tabular-nums">
            {t("billingPlans.modelsCount", { count: modelLimits.length })}
          </Badge>
        </button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        className="w-80 max-w-[calc(100vw-2rem)] p-2.5"
      >
        <div className="mb-2 border-b pb-2 text-xs font-medium text-muted-foreground">
          {t("billingPlans.allowedModels")} ({modelLimits.length})
        </div>
        {modelLimits.length > 6 ? (
          <Virtuoso
            style={{ height: 220 }}
            fixedItemHeight={34}
            data={modelLimits}
            computeItemKey={(_, modelId) => modelId}
            itemContent={(_, modelId) => (
              <div className="pb-1.5">
                <ModelBadge
                  model={modelId}
                  provider={providerByModel.get(modelId)}
                  showDetails={false}
                />
              </div>
            )}
          />
        ) : (
          <div className="flex flex-wrap gap-1.5">
            {modelLimits.map((modelId) => (
              <ModelBadge
                key={modelId}
                model={modelId}
                provider={providerByModel.get(modelId)}
                showDetails={false}
              />
            ))}
          </div>
        )}
      </PopoverContent>
    </Popover>
  );
}
