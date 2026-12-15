import { useTranslation } from "react-i18next";
import { GroupsBadge } from "@/components/GroupsBadge";
import type { BillingPlan } from "@/lib/api";
import { WINDOWS, nanoToUsd } from "@/lib/plan-limits";

type PlanProps = { plan: BillingPlan };

export function PlanLimits({ plan, inline = false }: PlanProps & { inline?: boolean }) {
  return (
    <dl className={inline ? "flex flex-wrap gap-x-4 gap-y-1" : "grid gap-y-0.5 text-start"}>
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
    <span className="text-muted-foreground">{t("billingPlans.groupsUnrestricted")}</span>
  );
}

export function PlanMultiplier({ plan }: PlanProps) {
  return <span className="tabular-nums">{plan.multiplier}×</span>;
}
