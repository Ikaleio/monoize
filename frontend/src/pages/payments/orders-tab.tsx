import { useFilterInput } from "@/hooks/use-filter-input";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { ReceiptText, TriangleAlert, Undo2 } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Checkbox } from "@/components/ui/checkbox";
import { Skeleton } from "@/components/ui/skeleton";
import { EmptyState } from "@/components/ui/empty-state";
import { QueryError } from "@/components/ui/query-error";
import { Label } from "@/components/ui/label";
import { DataTableShell } from "@/components/ui/data-table-shell";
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
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { OrderStatusBadge } from "@/components/recharge/order-status-badge";
import { OrderId } from "@/components/recharge/order-id";
import { PaginationFooter } from "@/pages/wallet/pagination-footer";
import { formatDateTime } from "@/lib/format-time";
import { toastApiError } from "@/lib/api-error";
import { formatUsdDecimal } from "@/lib/exact-decimal";
import type { RechargeOrder, RechargeOrderStatus } from "@/lib/api";
import {
  ORDER_STATUSES,
  SUPPORTS_REFUND,
  orderRefreshInterval,
} from "@/lib/recharge";
import {
  rechargeOrdersSWRKey,
  refundRechargeOrderOptimistic,
  useRechargeOrders,
} from "@/lib/swr";

const PAGE_SIZE = 20;

export interface OrderFilterState {
  status: RechargeOrderStatus | "all";
  username: string;
}

interface OrderFiltersProps {
  value: OrderFilterState;
  onChange: (next: OrderFilterState) => void;
}

/** RC-M3 status and username filters, rendered in the Payments toolbar row. */
export function OrderFilters({ value, onChange }: OrderFiltersProps) {
  const { t } = useTranslation();
  const username = useFilterInput(value.username, (next) =>
    onChange({ ...value, username: next }),
  );

  return (
    <div className="flex w-full flex-wrap items-center gap-2 sm:w-auto">
      <Select
        value={value.status}
        onValueChange={(status) =>
          onChange({
            ...value,
            status:
              ORDER_STATUSES.find((candidate) => candidate === status) ?? "all",
          })
        }
      >
        <SelectTrigger
          className="w-32 sm:w-40"
          aria-label={t("payments.statusFilter")}
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="all">{t("payments.statusAll")}</SelectItem>
          {ORDER_STATUSES.map((status) => (
            <SelectItem key={status} value={status}>
              {t(`wallet.status.${status}`)}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <Input
        {...username.input}
        type="search"
        aria-busy={username.pending}
        placeholder={t("payments.usernameFilterPlaceholder")}
        aria-label={t("payments.usernameFilter")}
        className="min-w-0 max-sm:flex-1 sm:w-56"
      />
    </div>
  );
}

interface OrdersTabProps {
  filters: OrderFilterState;
  offset: number;
  onOffsetChange: (offset: number) => void;
}

/**
 * RC-M3 Orders tab: the admin view of all users' orders with a per-row full
 * refund on paid orders, including retries after confirmed failure. Channels without provider-side refund
 * require the RC-R4 manual acknowledgment.
 */
export function OrdersTab({ filters, offset, onOffsetChange }: OrdersTabProps) {
  const { t } = useTranslation();
  const [refundTarget, setRefundTarget] = useState<RechargeOrder | null>(null);

  const queryFilters = useMemo(
    () => ({
      status: filters.status === "all" ? undefined : filters.status,
      username: filters.username || undefined,
    }),
    [filters],
  );
  const pageKey = rechargeOrdersSWRKey(PAGE_SIZE, offset, queryFilters);
  const { data, error, isLoading, isValidating, mutate } = useRechargeOrders(
    PAGE_SIZE,
    offset,
    queryFilters,
    { keepPreviousData: false, refreshInterval: orderRefreshInterval },
  );

  if (isLoading) {
    return (
      <DataTableShell aria-busy="true">
        <div className="divide-y">
          {Array.from({ length: 5 }).map((_, index) => (
            <div key={index} className="px-4 py-3">
              <Skeleton className="h-6 w-full" />
            </div>
          ))}
        </div>
      </DataTableShell>
    );
  }

  return (
    <>
      {error ? (
        <QueryError
          onRetry={mutate}
          retrying={isValidating}
          stale={data !== undefined}
        />
      ) : null}

      {data !== undefined ? (
        <DataTableShell
          isEmpty={data.orders.length === 0}
          emptyState={
            <EmptyState
              icon={<ReceiptText className="size-10" aria-hidden="true" />}
              title={t("payments.noOrders")}
            />
          }
        >
          <DataList columns="9.5rem minmax(0,1fr) minmax(0,1fr) 5.5rem 7rem 5rem 7.5rem 6.5rem">
            <DataListHeader>
              <DataListHead>{t("common.created")}</DataListHead>
              <DataListHead>{t("payments.user")}</DataListHead>
              <DataListHead>{t("wallet.channelCol")}</DataListHead>
              <DataListHead align="end">{t("wallet.credit")}</DataListHead>
              <DataListHead align="end">{t("wallet.payment")}</DataListHead>
              <DataListHead>{t("common.status")}</DataListHead>
              <DataListHead>{t("wallet.orderId")}</DataListHead>
              <DataListHead align="end">{t("payments.refund")}</DataListHead>
            </DataListHeader>
            <DataListBody aria-label={t("payments.ordersTab")}>
              {data?.orders.map((order) => (
                <OrderRow
                  key={order.id}
                  order={order}
                  onRefund={setRefundTarget}
                />
              ))}
            </DataListBody>
          </DataList>
          <div className="border-t px-4 pb-3 empty:hidden">
            {data ? (
              <PaginationFooter
                total={data.total}
                pageSize={PAGE_SIZE}
                offset={offset}
                onOffsetChange={onOffsetChange}
              />
            ) : null}
          </div>
        </DataTableShell>
      ) : null}

      {refundTarget && (
        <RefundDialog
          order={refundTarget}
          pageKey={pageKey}
          onClose={() => setRefundTarget(null)}
        />
      )}
    </>
  );
}

function refundNeedsReview(order: RechargeOrder) {
  return (
    order.status === "refund_pending" &&
    order.error_code === "alipay_refund_review"
  );
}

function OrderRow({
  order,
  onRefund,
}: {
  order: RechargeOrder;
  onRefund: (order: RechargeOrder) => void;
}) {
  const { t } = useTranslation();
  const reviewHelp = refundNeedsReview(order)
    ? t("payments.alipayRefundOnHold")
    : undefined;
  const warning = order.error_code === "alipay_refund_review" && (
    <span
      title={reviewHelp}
      className="inline-flex items-center gap-1 text-xs font-medium text-error-foreground"
    >
      <TriangleAlert className="size-4 shrink-0" aria-hidden="true" />
      {t("payments.alipayRefundReview")}
    </span>
  );
  return (
    <DataListRow>
      <DataListDetails
        title={
          <>
            {order.username || order.user_id} ·{" "}
            {formatUsdDecimal(order.credit_usd, 2)}
          </>
        }
        subtitle={
          <>
            {order.channel_name} · {formatDateTime(order.created_at)}
          </>
        }
        value={warning || <OrderStatusBadge status={order.status} />}
      >
        <DataListCell label={t("common.created")}>
          <span className="tabular-nums text-muted-foreground">
            {formatDateTime(order.created_at)}
          </span>
        </DataListCell>
        <DataListCell primary>
          {order.username ? (
            <span className="block truncate font-medium" title={order.username}>
              {order.username}
            </span>
          ) : (
            <span className="text-muted-foreground">—</span>
          )}
        </DataListCell>
        <DataListCell label={t("wallet.channelCol")}>
          <span className="block truncate" title={order.channel_name}>
            {order.channel_name}
          </span>
        </DataListCell>
        <DataListCell label={t("wallet.credit")} align="end">
          <span className="tabular-nums">
            {formatUsdDecimal(order.credit_usd, 2)}
          </span>
        </DataListCell>
        <DataListCell label={t("wallet.payment")} align="end">
          <span className="whitespace-nowrap tabular-nums">
            {order.pay_amount} {order.pay_currency}
          </span>
        </DataListCell>
        <DataListCell label={t("common.status")}>
          <OrderStatusBadge status={order.status} />
        </DataListCell>
        <DataListCell label={t("wallet.orderId")}>
          <OrderId id={order.id} errorCode={reviewHelp ?? order.error_code} />
        </DataListCell>
        <DataListActions className={warning ? "max-md:hidden" : undefined}>
          {warning ||
            ((order.status === "succeeded" ||
              order.status === "refund_failed") && (
              <Button
                variant="ghost"
                className="h-11 px-3 sm:h-9"
                onClick={() => onRefund(order)}
              >
                <Undo2 aria-hidden="true" />
                {t("payments.refund")}
              </Button>
            ))}
        </DataListActions>
      </DataListDetails>
    </DataListRow>
  );
}

function RefundDialog({
  order,
  pageKey,
  onClose,
}: {
  order: RechargeOrder;
  pageKey: string;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [manualChecked, setManualChecked] = useState(false);
  const [refunding, setRefunding] = useState(false);
  const needsManual = !SUPPORTS_REFUND[order.channel_type_id];
  const handleRefund = async () => {
    if (refunding) return;
    if (needsManual && !manualChecked) return;
    setRefunding(true);
    try {
      const result = await refundRechargeOrderOptimistic(
        order,
        needsManual,
        pageKey,
        (error) => toastApiError(error, t, t("payments.refundFailed")),
      );
      if (result.status === "refunded") toast.success(t("payments.refunded"));
      else if (refundNeedsReview(result))
        toast.warning(t("payments.alipayRefundOnHold"));
      else if (result.status === "refund_failed")
        toast.error(t("payments.refundFailed"));
      else toast.info(t("wallet.status.refund_pending"));
      onClose();
    } catch {
      // optimistic helper already rolled back and toasted; keep dialog open
    } finally {
      setRefunding(false);
    }
  };

  return (
    <AlertDialog
      open
      onOpenChange={(open) => {
        if (!open && !refunding) onClose();
      }}
    >
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t("payments.refundTitle")}</AlertDialogTitle>
          <AlertDialogDescription>
            {t("payments.refundDescription", {
              username: order.username ?? order.user_id,
            })}
          </AlertDialogDescription>
        </AlertDialogHeader>

        <dl className="grid gap-2 rounded-lg border p-3 text-sm">
          <div className="grid gap-1">
            <dt className="text-muted-foreground">{t("wallet.orderId")}</dt>
            <dd className="flex min-w-0 items-center gap-1">
              <OrderId id={order.id} full />
            </dd>
          </div>
          <div className="flex flex-wrap items-baseline justify-between gap-2">
            <dt className="text-muted-foreground">{t("wallet.channelCol")}</dt>
            <dd className="min-w-0 break-words">{order.channel_name}</dd>
          </div>
          <div className="flex flex-wrap items-baseline justify-between gap-2">
            <dt className="text-muted-foreground">
              {t("payments.paidAmount")}
            </dt>
            <dd className="font-medium tabular-nums">
              {order.pay_amount} {order.pay_currency}
            </dd>
          </div>
          <div className="flex flex-wrap items-baseline justify-between gap-2">
            <dt className="text-muted-foreground">{t("wallet.credit")}</dt>
            <dd className="font-medium tabular-nums">
              {formatUsdDecimal(order.credit_usd, 2)}
            </dd>
          </div>
        </dl>
        {needsManual && (
          <div className="flex items-start gap-3 rounded-lg border p-3">
            <Checkbox
              id="manual-refund"
              checked={manualChecked}
              onCheckedChange={(checked) => setManualChecked(checked === true)}
            />
            <Label
              htmlFor="manual-refund"
              className="text-sm font-normal leading-snug"
            >
              {t("payments.manualRefund", {
                amount: order.pay_amount,
                currency: order.pay_currency,
              })}
            </Label>
          </div>
        )}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={refunding}>
            {t("common.cancel")}
          </AlertDialogCancel>
          <Button
            variant="destructive"
            disabled={refunding || (needsManual && !manualChecked)}
            onClick={() => void handleRefund()}
          >
            {refunding ? t("common.loading") : t("payments.refund")}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
