import { RowAction } from "@/components/ui/row-action";
import { useContext, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { CircleDollarSign, Lock, Pencil, Plus, SearchX, Trash2 } from "lucide-react";
import { Virtuoso } from "react-virtuoso";
import { toastApiError } from "@/lib/api-error";
import { ModelIcon } from "@/components/ModelIcon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import {
  DataList,
  DataListActions,
  DataListCell,
  DataListHead,
  DataListHeader,
} from "@/components/ui/data-list";
import { virtualDataListComponents } from "@/components/ui/data-list-virtual";
import { DataTableShell, TableToolbarSearch } from "@/components/ui/data-table-shell";
import { EmptyState } from "@/components/ui/empty-state";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { QueryError } from "@/components/ui/query-error";
import { StatusBadge } from "@/components/ui/status";
import type { ModelPriceRecord } from "@/lib/api";
import { DashboardScrollParentContext } from "@/lib/dashboard-scroll";
import { formatDate, formatDateTime } from "@/lib/format-time";
import { deleteModelPriceOptimistic, useModelPrices, useUnpricedModels } from "@/lib/swr";
import { PriceCell } from "./PriceCell";
import { SOURCE_NAMES, isPriceRecordComplete, type PricingEditorTarget } from "./shared";

interface PricingTabProps {
  kind: "pricing" | "unpriced";
  search: string;
  setSearch: (value: string) => void;
  setEditorTarget: (target: PricingEditorTarget) => void;
}

export function ModelPricingTab({ kind, search, setSearch, setEditorTarget }: PricingTabProps) {
  const { t } = useTranslation();
  const pricing = kind === "pricing";
  const prices = useModelPrices();
  const missing = useUnpricedModels();
  const query = pricing ? prices : missing;
  const scrollParent = useContext(DashboardScrollParentContext);
  const [deleteTarget, setDeleteTarget] = useState<ModelPriceRecord | null>(null);
  const byId = useMemo(() => new Map(prices.data?.map((record) => [record.model_id, record])), [prices.data]);
  const models = useMemo(
    () => (pricing ? [...byId.keys()] : (missing.data?.models ?? [])),
    [pricing, byId, missing.data],
  );
  const needle = search.trim().toLowerCase();
  const filtered = useMemo(() => models.filter((id) => id.toLowerCase().includes(needle)), [models, needle]);
  const openCreate = () => setEditorTarget({ mode: "create", modelId: "", record: null });
  const action = (
    <Button onClick={openCreate}>
      <Plus aria-hidden="true" />
      {t("modelPricing.addPrice")}
    </Button>
  );

  const confirmDelete = async () => {
    if (!deleteTarget || !prices.data) return;
    await deleteModelPriceOptimistic(deleteTarget.model_id, prices.data, (error) =>
      toastApiError(error, t, t("modelPricing.deleteFailed")),
    ).catch(() => undefined);
  };

  if (query.isLoading || prices.isLoading) return <TablePageSkeleton showHeader={false} />;
  const failed = prices.error ? prices : query;
  return (
    <>
      <ConfirmDeleteDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={t("modelPricing.deleteTitle")}
        description={t("modelPricing.deleteConfirm", { model: deleteTarget?.model_id })}
        onConfirm={confirmDelete}
      />
      {failed.error && (
        <QueryError
          onRetry={() => failed.mutate()}
          retrying={failed.isValidating}
          stale={failed.data !== undefined}
        />
      )}
      {query.data && prices.data && (
        <DataTableShell
          toolbar={
            models.length > 0 && (
              <>
                <TableToolbarSearch
                  type="search"
                  value={search}
                  onChange={(event) => setSearch(event.target.value)}
                  placeholder={t("modelPricing.searchPlaceholder")}
                  aria-label={t("modelPricing.searchPlaceholder")}
                  autoComplete="off"
                />
                {pricing ? (
                  action
                ) : (
                  <p className="text-sm tabular-nums text-muted-foreground">
                    {t("modelPricing.unpricedCount", { count: filtered.length })}
                  </p>
                )}
              </>
            )
          }
          isEmpty={!models.length}
          emptyState={
            <EmptyState
              icon={<CircleDollarSign className="size-10" aria-hidden="true" />}
              title={t(pricing ? "modelPricing.noPrices" : "modelPricing.allPriced")}
              description={pricing ? t("modelPricing.noPricesDesc") : undefined}
              action={pricing && action}
            />
          }
        >
          {!filtered.length ? (
            <EmptyState
              variant="inline"
              icon={<SearchX className="size-8" aria-hidden="true" />}
              title={t("common.noMatchesTitle")}
            />
          ) : (
            <DataList columns={pricing ? "minmax(0,1fr) 6.5rem 7rem 7rem 7.5rem 5rem" : "minmax(0,1fr) 3rem"}>
              <DataListHeader>
                <DataListHead>{t("modelPricing.model")}</DataListHead>
                {pricing && (
                  <>
                    <DataListHead>{t("modelPricing.mode")}</DataListHead>
                    <DataListHead align="end">{t("modelPricing.inputPrice")}</DataListHead>
                    <DataListHead align="end">{t("modelPricing.outputPrice")}</DataListHead>
                    <DataListHead>{t("modelPricing.status")}</DataListHead>
                  </>
                )}
                <DataListHead align="end">{t("common.actions")}</DataListHead>
              </DataListHeader>
              {scrollParent && (
                <Virtuoso
                  customScrollParent={scrollParent}
                  data={filtered}
                  context={{
                    label: t(pricing ? "modelPricing.tabs.modelPricing" : "modelPricing.tabs.unpricedModels"),
                  }}
                  computeItemKey={(_index, model) => model}
                  components={virtualDataListComponents}
                  itemContent={(_index, model) => {
                    const record = byId.get(model);
                    const details =
                      pricing && record
                        ? `${record.source === "manual" ? t("modelPricing.manualSource") : (SOURCE_NAMES[record.source] ?? record.source)} · ${formatDate(record.updated_at)}`
                        : missing.data?.sources?.[model]
                            ?.map((source) => `${source.provider_name} / ${source.channel_name}`)
                            .join(" · ");
                    return (
                      <>
                        <DataListCell primary>
                          <div className="flex items-start gap-2">
                            <ModelIcon model={model} className="mt-0.5 size-4 shrink-0" />
                            <span className="min-w-0 font-mono font-medium [overflow-wrap:anywhere]">
                              {model}
                            </span>
                          </div>
                          {details && (
                            <p
                              title={pricing && record ? formatDateTime(record.updated_at) : undefined}
                              className="mt-1 pl-6 text-muted-foreground [overflow-wrap:anywhere]"
                            >
                              {details}
                            </p>
                          )}
                        </DataListCell>
                        {pricing && record && (
                          <>
                            <DataListCell label={t("modelPricing.mode", "Mode")}>
                              <span className="inline-flex flex-wrap items-center gap-1.5">
                                <span>
                                  {t(
                                    record.billing_mode === "per_request"
                                      ? "modelPricing.modePerRequest"
                                      : record.billing_mode === "tiered_expr"
                                        ? "modelPricing.modeTiered"
                                        : "modelPricing.modePerToken",
                                  )}
                                </span>
                                {record.billing_expr?.service_tiers?.fast ? (
                                  <Badge variant="outline">
                                    {t("modelPricing.serviceTierFastBadge", "fast")}
                                  </Badge>
                                ) : null}
                              </span>
                            </DataListCell>
                            <DataListCell label={t("modelPricing.inputPrice", "Input $/1M")} align="end">
                              <PriceCell record={record} side="input" />
                            </DataListCell>
                            <DataListCell label={t("modelPricing.outputPrice", "Output $/1M")} align="end">
                              <PriceCell record={record} side="output" />
                            </DataListCell>
                            <DataListCell label={t("modelPricing.status", "Status")}>
                              <span className="inline-flex flex-wrap items-center gap-1.5">
                                {!record.enabled ? (
                                  <Badge variant="secondary">{t("common.disabled")}</Badge>
                                ) : isPriceRecordComplete(record) ? (
                                  <StatusBadge variant="success">{t("common.enabled")}</StatusBadge>
                                ) : (
                                  <StatusBadge variant="warning" title={t("modelPricing.incompleteHint")}>
                                    {t("modelPricing.incomplete")}
                                  </StatusBadge>
                                )}
                                {record.locked_fields.length > 0 ? (
                                  <Badge
                                    variant="outline"
                                    className="gap-1"
                                    title={record.locked_fields.join(", ")}
                                  >
                                    <Lock className="size-3" aria-hidden="true" />
                                    {record.locked_fields.length}
                                  </Badge>
                                ) : null}
                              </span>
                            </DataListCell>
                          </>
                        )}
                        <DataListActions>
                          <RowAction
                            label={
                              pricing
                                ? t("common.editItem", { name: model })
                                : `${t("modelPricing.setPrice")}: ${model}`
                            }
                            onClick={() =>
                              setEditorTarget(
                                record
                                  ? { mode: "edit", modelId: model, record }
                                  : { mode: "create", modelId: model, record: null },
                              )
                            }
                          >
                            {pricing ? <Pencil /> : <CircleDollarSign />}
                          </RowAction>
                          {pricing && record && (
                            <RowAction
                              destructive
                              label={t("common.deleteItem", { name: model })}
                              onClick={() => setDeleteTarget(record)}
                            >
                              <Trash2 />
                            </RowAction>
                          )}
                        </DataListActions>
                      </>
                    );
                  }}
                />
              )}
            </DataList>
          )}
        </DataTableShell>
      )}
    </>
  );
}
