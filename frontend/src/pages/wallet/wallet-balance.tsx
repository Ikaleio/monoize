import { useTranslation } from "react-i18next";
import { StatusBadge } from "@/components/ui/status";
import { formatUsdDecimal } from "@/lib/exact-decimal";
import { cn } from "@/lib/utils";
import type { User } from "@/lib/api";

export function WalletBalance({
  user,
  className,
}: {
  user: User;
  className?: string;
}) {
  const { t } = useTranslation();
  return (
    <section
      aria-labelledby="wallet-balance-heading"
      className={cn("rounded-lg border bg-card px-3 py-2 md:px-6 md:py-5", className)}
    >
      <div className="flex flex-wrap items-center justify-between gap-5">
        <div className="min-w-0 max-md:flex max-md:w-full max-md:flex-wrap max-md:items-center max-md:justify-between max-md:gap-2">
          <div className="flex flex-wrap items-center gap-2 md:mb-2 md:gap-3">
            <h2
              id="wallet-balance-heading"
              className="text-sm font-medium text-muted-foreground md:text-base"
            >
              {t("wallet.balanceTitle")}
            </h2>
            {user.balance_unlimited ? (
              <StatusBadge variant="info">{t("wallet.unlimited")}</StatusBadge>
            ) : null}
          </div>
          <div
            className="flex flex-wrap items-baseline gap-3"
            aria-live="polite"
            aria-atomic="true"
          >
            <span className="min-w-0 break-all text-xl font-semibold tracking-tight tabular-nums md:text-4xl">
              {formatUsdDecimal(user.balance_usd, 2)}
            </span>
            <span className="text-sm text-muted-foreground">USD</span>
          </div>
        </div>
      </div>
      <p className="mt-1 text-xs leading-relaxed text-muted-foreground md:mt-4 md:border-t md:pt-3 md:text-sm">
        {t("wallet.prepaidBalanceHelp")}
      </p>
    </section>
  );
}
