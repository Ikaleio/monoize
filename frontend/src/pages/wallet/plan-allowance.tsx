import { Link } from "react-router-dom";
import { useAuth } from "@/hooks/use-auth";
import { useMediaQuery } from "@/hooks/use-media-query";
import { Fragment, useState } from "react";
import { useTranslation } from "react-i18next";
import { PlanUsage } from "@/components/plan-usage";
import { PlanGroups, PlanLimits, PlanModels } from "@/components/plan-terms";
import { CalendarClock, LoaderCircle, ShoppingCart } from "lucide-react";
import { toast } from "sonner";
import type { TFunction } from "i18next";
import { GroupsBadge } from "@/components/GroupsBadge";
import { Alert, AlertDescription } from "@/components/ui/alert";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Separator } from "@/components/ui/separator";
import { Skeleton } from "@/components/ui/skeleton";
import { formatNanoUsd } from "@/lib/exact-decimal";
import { formatDateTime } from "@/lib/format-time";
import {
  purchaseBillingPlanOptimistic,
  useBillingPlanMarketplace,
  useBillingPlanSubscription,
} from "@/lib/swr";
import type { BillingPlan, BillingPlanPrice } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { QueryError } from "@/components/ui/query-error";

const SECONDS_PER_DAY = 86400;
const SECONDS_PER_HOUR = 3600;
const SECONDS_PER_MINUTE = 60;

/** Exact plan duration in the largest unit that divides it; never rounds. */
function formatPlanDuration(seconds: number, t: TFunction): string {
  if (seconds % SECONDS_PER_DAY === 0) {
    return t("wallet.duration.days", { count: seconds / SECONDS_PER_DAY });
  }
  if (seconds % SECONDS_PER_HOUR === 0) {
    return t("wallet.duration.hours", { count: seconds / SECONDS_PER_HOUR });
  }
  if (seconds % SECONDS_PER_MINUTE === 0) {
    return t("wallet.duration.minutes", { count: seconds / SECONDS_PER_MINUTE });
  }
  return t("wallet.duration.seconds", { count: seconds });
}

/** BP-UI4 price label: `$29 / 30 天`. */
function formatPlanPrice(price: BillingPlanPrice, t: TFunction): string {
  return t("wallet.planPrice", {
    price: `$${price.price_usd}`,
    duration: formatPlanDuration(price.duration_seconds, t),
  });
}

interface PurchaseTarget {
  planId: string;
  planName: string;
  price: BillingPlanPrice;
}

function PlanAllowanceSkeleton({ className }: { className?: string }) {
  return (
    <section className={className} aria-busy="true">
      <CardHeader className="gap-2 space-y-0 p-5 max-md:px-3 max-md:py-2">
        <Skeleton className="h-6 w-40" />
        <Skeleton className="h-4 w-64 max-w-full" />
      </CardHeader>
      <CardContent className="grid gap-5 p-5 sm:grid-cols-2">
        {Array.from({ length: 4 }).map((_, index) => (
          <div key={index} className="flex flex-col gap-2">
            <Skeleton className="h-4 w-28" />
            <Skeleton className="h-2 w-full" />
          </div>
        ))}
      </CardContent>
    </section>
  );
}

function PlanCatalogItem({
  plan,
  purchasing,
  onSelectPrice,
}: {
  plan: BillingPlan;
  purchasing: string | null;
  onSelectPrice: (target: {
    planId: string;
    planName: string;
    price: BillingPlanPrice;
  }) => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,20rem)] md:items-center">
      <div className="flex min-w-0 flex-col gap-1.5">
        <h3 className="font-semibold">{plan.name}</h3>
        {plan.description ? (
          <p className="text-sm text-muted-foreground">{plan.description}</p>
        ) : null}
        <div className="space-y-2 text-sm">
          <PlanLimits plan={plan} inline />
          <div className="flex flex-wrap items-center gap-2">
            <PlanGroups plan={plan} />
            {plan.model_limits?.length > 0 ? (
              <PlanModels modelLimits={plan.model_limits} />
            ) : null}
          </div>
        </div>
      </div>
      <div className="flex flex-wrap gap-2 md:justify-end">
        {plan.prices.map((price) => (
          <Button
            key={price.id}
            type="button"
            variant="outline"
            className="h-11"
            disabled={purchasing !== null}
            onClick={() =>
              onSelectPrice({ planId: plan.id, planName: plan.name, price })
            }
          >
            <ShoppingCart data-icon="inline-start" aria-hidden="true" />
            <span className="tabular-nums">{formatPlanPrice(price, t)}</span>
          </Button>
        ))}
      </div>
    </div>
  );
}

function PurchaseFacts({
  price,
  expiresAt,
  balanceAfter,
  insufficient,
}: {
  price: PurchaseTarget["price"];
  expiresAt: number;
  /** `null` for an account without a limit. */
  balanceAfter: bigint | null;
  insufficient: boolean;
}) {
  const { t } = useTranslation();
  return (
    <dl className="grid gap-2 rounded-lg border p-3 text-sm">
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <dt className="text-muted-foreground">{t("wallet.purchaseDeduct")}</dt>
        <dd className="font-medium tabular-nums">
          {formatNanoUsd(price.price_nano_usd, 2)}
        </dd>
      </div>
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <dt className="text-muted-foreground">{t("wallet.purchaseBalanceAfter")}</dt>
        <dd
          className={
            insufficient
              ? "font-medium tabular-nums text-error-foreground"
              : "font-medium tabular-nums"
          }
        >
          {balanceAfter === null
            ? t("wallet.unlimited")
            : formatNanoUsd(balanceAfter, 2)}
        </dd>
      </div>
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <dt className="text-muted-foreground">{t("wallet.purchaseStarts")}</dt>
        <dd>{t("wallet.purchaseStartsNow")}</dd>
      </div>
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <dt className="text-muted-foreground">{t("wallet.purchaseExpires")}</dt>
        <dd className="tabular-nums">
          {formatDateTime(expiresAt)}
        </dd>
      </div>
    </dl>
  );
}

export function PlanAllowance({
  className,
  onRecharge,
}: {
  className?: string;
  /** Switches the wallet to the recharge tab (ACC-3 insufficient balance). */
  onRecharge: () => void;
}) {
  const { t } = useTranslation();
  const { user } = useAuth();
  const compact = useMediaQuery("(max-width: 767px)");
  const isAdmin = user?.role === "admin" || user?.role === "super_admin";
  const {
    data: subscription,
    error: subscriptionError,
    isLoading,
    isValidating: subscriptionValidating,
    mutate: mutateSubscription,
  } = useBillingPlanSubscription();
  const {
    data: plans,
    error: plansError,
    isLoading: plansLoading,
    isValidating: plansValidating,
    mutate: mutatePlans,
  } = useBillingPlanMarketplace();
  const [purchasing, setPurchasing] = useState<string | null>(null);
  const [purchaseTarget, setPurchaseTarget] = useState<PurchaseTarget | null>(null);

  if (isLoading || plansLoading) {
    return <PlanAllowanceSkeleton className={className} />;
  }

  const balanceAfter =
    purchaseTarget && user && !user.balance_unlimited
      ? BigInt(user.balance_nano_usd) - BigInt(purchaseTarget.price.price_nano_usd)
      : null;
  const insufficient = balanceAfter !== null && balanceAfter < 0n;

  const confirmPurchase = async () => {
    if (!purchaseTarget || purchasing !== null || insufficient) return;
    const { planId, price } = purchaseTarget;
    setPurchasing(price.id);
    try {
      await purchaseBillingPlanOptimistic(planId, price.id, price.price_nano_usd);
      toast.success(t("wallet.purchaseSuccess"));
      setPurchaseTarget(null);
    } catch (error) {
      toastApiError(error, t, t("wallet.purchaseFailed"));
    } finally {
      setPurchasing(null);
    }
  };

  const hasBlockingError =
    (subscriptionError && subscription === undefined) ||
    (plansError && plans === undefined);

  return (
    <section
      role="region"
      className={className}
      aria-labelledby="wallet-plan-heading"
    >
      <CardHeader className="gap-2 space-y-0 p-5 max-md:px-3 max-md:py-2">
        <div className="flex items-center gap-2">
          <CardTitle id="wallet-plan-heading" className="text-base">
            {t(subscription ? "wallet.planTitle" : "nav.billingPlans")}
          </CardTitle>
        </div>
      </CardHeader>

      <CardContent className="px-5 pb-5 max-md:px-3 max-md:pb-3">
        {hasBlockingError ? (
          <QueryError
            onRetry={() => Promise.all([mutateSubscription(), mutatePlans()])}
            retrying={subscriptionValidating || plansValidating}
          />
        ) : subscription ? (
          <div className="flex flex-col gap-5 max-md:gap-3">
            <div className="grid gap-4 max-md:gap-2 sm:grid-cols-2 sm:items-start">
              <div className="flex min-w-0 flex-col gap-1">
                <span className="break-words text-xl font-semibold">
                  {subscription.plan_name}
                </span>
                {subscription.plan_description ? (
                  <p className="break-words text-sm leading-relaxed text-muted-foreground">
                    {subscription.plan_description}
                  </p>
                ) : null}
              </div>
              <div className="flex min-w-0 flex-col items-start gap-2 sm:items-end">
                <div className="flex flex-wrap items-center gap-1.5">
                  <GroupsBadge groupIds={subscription.group_ids} />
                  {subscription.model_limits?.length > 0 ? (
                    <PlanModels modelLimits={subscription.model_limits} />
                  ) : null}
                </div>
                <span className="inline-flex items-start gap-1.5 text-sm leading-relaxed text-muted-foreground">
                  <CalendarClock
                    className="mt-0.5 size-4 shrink-0"
                    aria-hidden="true"
                  />
                  {t("wallet.planExpires", {
                    time: formatDateTime(subscription.expires_at),
                  })}
                </span>
              </div>
            </div>

            <Separator />
            <PlanUsage subscription={subscription} compact={compact} />
          </div>
        ) : !plans?.length ? (
          <div className="flex flex-wrap items-center justify-between gap-4 rounded-md bg-muted/40 p-4">
            <div className="space-y-2">
              <p className="text-base font-medium">{t("wallet.noPlan")}</p>
              <p className="text-sm text-muted-foreground">
                {t("wallet.noListedPlans")}
              </p>
            </div>
            {isAdmin ? (
              <Button asChild variant="outline" className="h-11">
                <Link to="/dashboard/plans">{t("wallet.configurePlans")}</Link>
              </Button>
            ) : null}
          </div>
        ) : (
          <div className="flex flex-col">
            {plans.map((plan, index) => (
              <Fragment key={plan.id}>
                {index > 0 ? <Separator className="my-4" /> : null}
                <PlanCatalogItem
                  plan={plan}
                  purchasing={purchasing}
                  onSelectPrice={setPurchaseTarget}
                />
              </Fragment>
            ))}
          </div>
        )}
      </CardContent>

      <AlertDialog
        open={purchaseTarget !== null}
        onOpenChange={(open) => {
          if (!open && purchasing === null) setPurchaseTarget(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("wallet.purchaseConfirmTitle")}</AlertDialogTitle>
            <AlertDialogDescription>
              {purchaseTarget
                ? t("wallet.purchaseConfirmPlan", {
                    plan: purchaseTarget.planName,
                    price: formatPlanPrice(purchaseTarget.price, t),
                  })
                : null}
            </AlertDialogDescription>
          </AlertDialogHeader>
          {purchaseTarget ? (
            <PurchaseFacts
              price={purchaseTarget.price}
              expiresAt={Date.now() + purchaseTarget.price.duration_seconds * 1000}
              balanceAfter={balanceAfter}
              insufficient={insufficient}
            />
          ) : null}
          {insufficient ? (
            <Alert variant="destructive">
              <AlertDescription className="flex flex-col items-start gap-3">
                <p>{t("wallet.purchaseInsufficient")}</p>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => {
                    setPurchaseTarget(null);
                    onRecharge();
                  }}
                >
                  {t("wallet.goRecharge")}
                </Button>
              </AlertDescription>
            </Alert>
          ) : null}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={purchasing !== null}>
              {t("common.cancel")}
            </AlertDialogCancel>
            <Button
              type="button"
              className="bg-wallet-action text-wallet-action-foreground hover:bg-wallet-action/90"
              disabled={purchasing !== null || insufficient}
              onClick={() => void confirmPurchase()}
            >
              {purchasing !== null ? (
                <LoaderCircle
                  data-icon="inline-start"
                  className="animate-spin"
                  aria-hidden="true"
                />
              ) : null}
              {t("wallet.purchaseConfirm")}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  );
}
