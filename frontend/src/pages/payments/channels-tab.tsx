import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { CreditCard, Pencil, Trash2, TriangleAlert } from "lucide-react";
import { SITE_ORIGIN_LINK } from "@/components/settings/site-origin-link";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { Skeleton } from "@/components/ui/skeleton";
import { EmptyState } from "@/components/ui/empty-state";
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
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import { QueryError } from "@/components/ui/query-error";
import type { PaymentChannel } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { cn } from "@/lib/utils";
import {
  deletePaymentChannelOptimistic,
  updatePaymentChannelOptimistic,
  usePaymentChannels,
  useSettings,
} from "@/lib/swr";

interface ChannelsTabProps {
  onEdit: (channel: PaymentChannel) => void;
}

/**
 * RC-M2 Channels tab: full §9.2 listing with optimistic enabled toggle and a
 * delete confirmation naming the channel. The page owns the create/edit dialog.
 */
export function ChannelsTab({ onEdit }: ChannelsTabProps) {
  const { t } = useTranslation();
  const { data, error, isLoading, isValidating, mutate } = usePaymentChannels();
  const { data: settings } = useSettings();
  const originUnset =
    settings !== undefined && !settings.site_public_origin.trim();
  const channels = useMemo(() => data ?? [], [data]);
  const [deleteTarget, setDeleteTarget] = useState<PaymentChannel | null>(null);

  const toggleEnabled = async (channel: PaymentChannel, enabled: boolean) => {
    if (
      enabled &&
      channel.type_id === "stripe" &&
      !channel.webhook_configured
    ) {
      onEdit(channel);
      return;
    }
    await updatePaymentChannelOptimistic(
      channel.id,
      { enabled },
      channels,
      (toggleError) =>
        toastApiError(toggleError, t, t("payments.toggleFailed")),
    ).catch(() => undefined);
  };

  const handleDelete = async () => {
    if (!deleteTarget) return;
    await deletePaymentChannelOptimistic(
      deleteTarget.id,
      channels,
      (deleteError) =>
        toastApiError(deleteError, t, t("payments.deleteFailed")),
    ).catch(() => undefined);
  };

  if (isLoading) return <ChannelsLoading />;

  return (
    <>
      {originUnset ? (
        <Alert variant="destructive" className="mb-3">
          <TriangleAlert aria-hidden="true" />
          <AlertTitle>{t("payments.originUnsetTitle")}</AlertTitle>
          <AlertDescription>
            <Link
              to={SITE_ORIGIN_LINK}
              className="font-medium underline underline-offset-4"
            >
              {t("payments.originUnsetAction")}
            </Link>
          </AlertDescription>
        </Alert>
      ) : null}
      {error ? (
        <QueryError
          onRetry={mutate}
          retrying={isValidating}
          stale={data !== undefined}
        />
      ) : null}

      {data !== undefined ? (
        <DataTableShell
          isEmpty={channels.length === 0}
          emptyState={
            <EmptyState
              icon={<CreditCard className="size-10" aria-hidden="true" />}
              title={t("payments.noChannelsTitle")}
            />
          }
        >
          <DataList columns="minmax(0,1.2fr) 5rem 4.5rem minmax(0,1fr) minmax(0,1fr) 4.5rem 5rem">
            <DataListHeader>
              <DataListHead>{t("payments.name")}</DataListHead>
              <DataListHead>{t("payments.type")}</DataListHead>
              <DataListHead>{t("payments.currency")}</DataListHead>
              <DataListHead align="end">{t("payments.rate")}</DataListHead>
              <DataListHead align="end">
                {t("payments.creditBounds")}
              </DataListHead>
              <DataListHead>{t("payments.enabled")}</DataListHead>
              <DataListHead align="end">{t("common.actions")}</DataListHead>
            </DataListHeader>
            <DataListBody aria-label={t("payments.channelsTab")}>
              {channels.map((channel) => (
                <ChannelRow
                  key={channel.id}
                  channel={channel}
                  onEdit={onEdit}
                  onDelete={setDeleteTarget}
                  onToggle={toggleEnabled}
                />
              ))}
            </DataListBody>
          </DataList>
        </DataTableShell>
      ) : null}

      <ConfirmDeleteDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={t("payments.deleteTitle")}
        description={t("payments.deleteDescription", {
          name: deleteTarget?.name,
        })}
        onConfirm={handleDelete}
      />
    </>
  );
}

function ChannelRow({
  channel,
  onEdit,
  onDelete,
  onToggle,
}: {
  channel: PaymentChannel;
  onEdit: (channel: PaymentChannel) => void;
  onDelete: (channel: PaymentChannel) => void;
  onToggle: (channel: PaymentChannel, enabled: boolean) => void;
}) {
  const { t } = useTranslation();
  const sandbox =
    channel.type_id === "alipay" && channel.config.environment === "sandbox";
  const name = sandbox
    ? `${t("payments.sandbox")} · ${channel.name}`
    : channel.name;
  return (
    <DataListRow>
      <DataListDetails
        title={name}
        subtitle={
          <>
            {t(`payments.types.${channel.type_id}`)} · 1 USD ={" "}
            {channel.usd_rate} {channel.currency}
          </>
        }
        value={t(channel.enabled ? "common.enabled" : "common.disabled")}
      >
        <DataListCell primary>
          <span
            className={cn(
              "block truncate font-medium",
              !channel.enabled && "text-muted-foreground",
            )}
            title={name}
          >
            {name}
          </span>
        </DataListCell>
        <DataListCell label={t("payments.type")}>
          {t(`payments.types.${channel.type_id}`)}
        </DataListCell>
        <DataListCell label={t("payments.currency")}>
          {channel.currency}
        </DataListCell>
        <DataListCell label={t("payments.rate")} align="end">
          <span className="tabular-nums">
            {t("payments.rateValue", {
              rate: channel.usd_rate,
              currency: channel.currency,
            })}
          </span>
        </DataListCell>
        <DataListCell label={t("payments.creditBounds")} align="end">
          <span className="tabular-nums">
            ${channel.min_credit_usd} – ${channel.max_credit_usd}
          </span>
        </DataListCell>
        <DataListCell label={t("payments.enabled")}>
          <Switch
            className="align-middle"
            checked={channel.enabled}
            aria-label={t("common.enableItem", { name: channel.name })}
            onCheckedChange={(checked) => onToggle(channel, checked)}
          />
        </DataListCell>
        <DataListActions>
          <Button
            variant="ghost"
            size="icon"
            className="size-11 touch-manipulation sm:size-9"
            aria-label={t("common.editItem", { name: channel.name })}
            onClick={() => onEdit(channel)}
          >
            <Pencil />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            className="size-11 touch-manipulation sm:size-9"
            aria-label={t("common.deleteItem", { name: channel.name })}
            onClick={() => onDelete(channel)}
          >
            <Trash2 className="text-error-foreground" />
          </Button>
        </DataListActions>
      </DataListDetails>
    </DataListRow>
  );
}

function ChannelsLoading() {
  return (
    <DataTableShell aria-busy="true">
      <div className="divide-y">
        {Array.from({ length: 3 }).map((_, index) => (
          <div key={index} className="px-4 py-3">
            <Skeleton className="h-6 w-full" />
          </div>
        ))}
      </div>
    </DataTableShell>
  );
}
