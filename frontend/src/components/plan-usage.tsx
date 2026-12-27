import { useTranslation } from "react-i18next";
import { Progress } from "@/components/ui/progress";
import type { BillingPlanSubscription } from "@/lib/api";
import { formatNanoUsd, isSignedIntegerString } from "@/lib/exact-decimal";
import { cn } from "@/lib/utils";

const PLAN_WINDOWS = [
  ["fiveHour", "five_hour"],
  ["twentyFourHour", "twenty_four_hour"],
  ["sevenDay", "seven_day"],
  ["thirtyDay", "thirty_day"],
] as const;

function planUsagePercent(usedRaw: string, limitRaw: string): number {
  if (!isSignedIntegerString(usedRaw) || !isSignedIntegerString(limitRaw)) return 0;
  const used = BigInt(usedRaw);
  const limit = BigInt(limitRaw);
  if (limit <= 0n) return 0;
  return Math.max(0, Math.min(100, Number((used * 10_000n) / limit) / 100));
}

function formatResetTime(value: string, locale: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "—";
  return new Intl.DateTimeFormat(locale, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  }).format(date);
}

export function PlanUsage({
  subscription,
  compact = false,
}: {
  subscription: BillingPlanSubscription;
  compact?: boolean;
}) {
  const { t, i18n } = useTranslation();
  const windows = PLAN_WINDOWS.flatMap(([labelKey, windowKey]) => {
    const window = subscription.windows[windowKey];
    return window ? [{ labelKey, windowKey, window }] : [];
  });

  return (
    <div
      className={
        compact ? "flex flex-col gap-3" : "grid grid-cols-[repeat(auto-fit,minmax(min(100%,12rem),1fr))] gap-5"
      }
    >
      {windows.map(({ labelKey, windowKey, window }) => {
        const percent = planUsagePercent(window.used_nano_usd, window.limit_nano_usd);
        const usageLabel = t("userMenu.usedOfLimit", {
          used: formatNanoUsd(window.used_nano_usd, 2),
          limit: formatNanoUsd(window.limit_nano_usd, 2),
        });
        return (
          <div key={windowKey} className="flex min-w-0 flex-col gap-1.5">
            <div className={compact ? "flex items-baseline justify-between gap-2" : "flex flex-col gap-1"}>
              <span className="text-sm font-medium">
                {t("usageHome.windowUsed", { window: t(`userMenu.windows.${labelKey}`) })}
              </span>
              <span
                className={
                  compact
                    ? "min-w-0 truncate text-sm tabular-nums"
                    : "break-all text-lg font-semibold tabular-nums"
                }
                title={usageLabel}
              >
                {usageLabel}
              </span>
            </div>
            <div
              className={cn(
                "flex flex-col gap-1.5",
                compact && "max-md:flex-row max-md:items-center max-md:gap-3",
              )}
            >
              <Progress
                value={percent}
                className="h-1.5"
                aria-label={t("userMenu.windowUsageLabel", {
                  window: t(`userMenu.windows.${labelKey}`),
                  usage: usageLabel,
                })}
              />
              <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
                {window.next_reset_at
                  ? t("userMenu.resetsAt", {
                      time: formatResetTime(window.next_reset_at, i18n.resolvedLanguage ?? i18n.language),
                    })
                  : t("userMenu.fullyAvailable")}
              </span>
            </div>
          </div>
        );
      })}
    </div>
  );
}
