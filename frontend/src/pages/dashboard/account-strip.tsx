import { ArrowUpRight } from "lucide-react";
import { Link } from "react-router-dom";
import { useTranslation } from "react-i18next";
import type { BillingPlanSubscription, User } from "@/lib/api";
import { formatNanoUsd } from "@/lib/exact-decimal";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { PlanUsage } from "@/components/plan-usage";
import { StatusBadge } from "@/components/ui/status";
import { useIsMobile } from "@/hooks/use-mobile";

export function AccountStrip({
  user,
  plan,
  canTopUp,
}: {
  user: User;
  plan: BillingPlanSubscription | null;
  canTopUp: boolean;
}) {
  const { t, i18n } = useTranslation();
  const mobile = useIsMobile();
  if (!plan && user.balance_unlimited) return null;
  const balance = user.balance_unlimited
    ? t("wallet.unlimited")
    : formatNanoUsd(user.balance_nano_usd, 2);
  const wallet = (
    <Button
      asChild
      variant="link"
      size="sm"
      className="h-6 self-start px-0 text-primary"
    >
      <Link
        to={canTopUp ? "/dashboard/wallet?tab=recharge" : "/dashboard/wallet"}
      >
        {canTopUp ? t("dashboard.account.topUp") : t("usageHome.wallet")}
        <ArrowUpRight />
      </Link>
    </Button>
  );
  if (!plan)
    return (
      <Card className="flex flex-wrap items-center gap-x-4 gap-y-1 px-4 py-3">
        <span className="text-sm text-muted-foreground">
          {t("wallet.balanceTitle")}
        </span>
        <strong className="font-display text-2xl font-medium tabular-nums">
          {balance}
        </strong>
        <div className="ml-auto">{wallet}</div>
      </Card>
    );
  const windows = Object.values(plan.windows).filter((w) => w != null);
  const limiting = windows.reduce(
    (a, b) =>
      BigInt(a.remaining_nano_usd) <= BigInt(b.remaining_nano_usd) ? a : b,
    windows[0],
  );
  const remaining = limiting ? BigInt(limiting.remaining_nano_usd) : null;
  const low =
    remaining !== null && remaining * 10n <= BigInt(limiting.limit_nano_usd);
  const expires = new Intl.DateTimeFormat(i18n.resolvedLanguage, {
    dateStyle: "medium",
    timeStyle: "short",
  }).format(new Date(plan.expires_at));
  const amount =
    "font-display text-2xl font-medium tabular-nums tracking-tight sm:text-3xl [overflow-wrap:anywhere]";
  return (
    <Card
      aria-label={t("dashboard.account.overviewTitle")}
      className="overflow-hidden"
    >
      <CardContent className="grid p-0 xl:grid-cols-[1fr_1.05fr]">
        <div className="grid grid-cols-[.85fr_1.15fr] divide-x">
          <div className="flex min-w-0 flex-col justify-center gap-1 px-3 py-3 sm:px-5 sm:py-4">
            <span className="text-sm font-medium text-muted-foreground">
              {t("wallet.balanceTitle")}
            </span>
            <div className={amount}>{balance}</div>
            {wallet}
          </div>
          <div className="flex min-w-0 flex-col justify-center gap-1 px-3 py-3 sm:px-5 sm:py-4">
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
              <span className="text-sm font-medium text-muted-foreground">
                {t("usageHome.remaining")}
              </span>
              {low ? (
                <StatusBadge className="px-1.5 py-0" variant="warning">
                  {t(
                    remaining === 0n ? "usageHome.exhausted" : "usageHome.low",
                  )}
                </StatusBadge>
              ) : null}
            </div>
            <div className={`${amount} ${low ? "text-warning" : ""}`}>
              {remaining === null
                ? t("wallet.unlimited")
                : formatNanoUsd(remaining, 2)}
            </div>
            <span className="break-words text-xs leading-5 text-muted-foreground">
              <b className="font-medium text-foreground">{plan.plan_name}</b>
              <span className="hidden sm:inline"> · </span>
              <span className="max-sm:block">
                {t("usageHome.expires", { time: expires })}
              </span>
            </span>
          </div>
        </div>
        <div className="flex min-w-0 flex-col justify-center border-t px-3 py-3 sm:px-5 sm:py-4 xl:border-l xl:border-t-0">
          <PlanUsage subscription={plan} compact={mobile} />
        </div>
        {remaining === 0n && (
          <p className="col-span-full border-t bg-warning-soft px-4 py-2 text-sm text-warning-foreground">
            {t("usageHome.balanceFallback")}
          </p>
        )}
      </CardContent>
    </Card>
  );
}
