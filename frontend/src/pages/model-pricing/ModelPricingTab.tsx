import { RowAction } from "@/components/ui/row-action";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { CircleDollarSign, Pencil, Plus, SearchX, Trash2 } from "lucide-react";
import { toastApiError } from "@/lib/api-error";
import { ModelIcon } from "@/components/ModelIcon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import { DataListActions, DataListCell, DataListDetails, DataListHead } from "@/components/ui/data-list";
import { VirtualDataList } from "@/components/ui/data-list-virtual";
import { DataTableShell, TableToolbarSearch } from "@/components/ui/data-table-shell";
import { EmptyState } from "@/components/ui/empty-state";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { QueryError } from "@/components/ui/query-error";
import { StatusBadge } from "@/components/ui/status";
import {
  isApplicable,
  modeOf,
  officialNews,
  priceView,
  type ModelPriceRecord,
} from "@/lib/price-sheet";
import { formatDate, formatDateTime } from "@/lib/format-time";
import { deleteModelPriceOptimistic, useModelPrices, useSettings, useUnpricedModels } from "@/lib/swr";
import { PriceCell, PriceSummary } from "./PriceCell";
import { describeFactor } from "./price-conditions";
import { MODE_LABELS, SOURCE_NAMES, type PricingEditorTarget } from "./shared";

interface PricingTabProps {
  kind: "pricing" | "unpriced";
  search: string;
  setSearch: (value: string) => void;
  setEditorTarget: (target: PricingEditorTarget) => void;
}

function PriceStatus({ record }: { record: ModelPriceRecord }) {
  const { t } = useTranslation();
  if (!record.enabled) return <Badge variant="secondary">{t("common.disabled")}</Badge>;
  if (record.retired && !record.custom)
    return (
      <Badge variant="secondary" title={t("modelPricing.retiredNotice")}>
        {t("modelPricing.retired")}
      </Badge>
    );
  if (!isApplicable(record))
    return (
      <StatusBadge variant="warning" title={t("modelPricing.incompleteHint")}>
        {t("modelPricing.incomplete")}
      </StatusBadge>
    );
  const news = officialNews(record);
  if (news)
    return (
      <StatusBadge variant="warning" title={t(`modelPricing.official_${news}_notice`)}>
        {t(`modelPricing.official_${news}`)}
      </StatusBadge>
    );
  return <StatusBadge variant="success">{t("common.enabled")}</StatusBadge>;
}

export function ModelPricingTab({ kind, search, setSearch, setEditorTarget }: PricingTabProps) {
  const { t } = useTranslation();
  const pricing = kind === "pricing";
  const prices = useModelPrices({ refreshInterval: 60_000 });
  const { data: settings, isLoading: settingsLoading } = useSettings();
  const aliases = useMemo(() => new Map(Object.entries(settings?.pricing_model_aliases ?? {})), [settings]);
  const missing = useUnpricedModels();
  const query = pricing ? prices : missing;
  const [deleteTarget, setDeleteTarget] = useState<ModelPriceRecord | null>(null);
  const byId = useMemo(() => new Map(prices.data?.map((record) => [record.model_id, record])), [prices.data]);
  const models = useMemo(
    () => (pricing ? [...new Set([...byId.keys(), ...aliases.keys()])].sort() : (missing.data?.models ?? [])),
    [pricing, byId, aliases, missing.data],
  );
  const needle = search.trim().toLowerCase();
  const filtered = useMemo(
    () => (needle ? models.filter((id) => id.toLowerCase().includes(needle)) : models),
    [models, needle],
  );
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

  if (query.isLoading || prices.isLoading || settingsLoading) return <TablePageSkeleton showHeader={false} />;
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
          fillHeight
          toolbar={
            models.length > 0 && (
              <>
                <TableToolbarSearch
                  containerClassName="min-w-0 max-md:flex-1"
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
            <VirtualDataList
              key={needle}
              columns={pricing ? "minmax(0,1fr) 6.5rem 7rem 7rem 7.5rem 5rem" : "minmax(0,1fr) 3rem"}
              data={filtered}
              label={t(pricing ? "modelPricing.tabs.modelPricing" : "modelPricing.tabs.unpricedModels")}
              itemKey={(model) => model}
              header={
                <>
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
                </>
              }
            >
              {(model) => {
                const alias = aliases.get(model);
                const targetId = alias ?? model;
                const record = byId.get(targetId);
                const price = record && priceView(record);
                const origin =
                  record?.origin.provider ??
                  SOURCE_NAMES[record?.source ?? ""] ??
                  record?.source;
                const source = record?.custom
                  ? t("modelPricing.custom")
                  : String(origin);
                // The next sync would bring back any other row.
                const canDelete =
                  record && (!record.official || record.retired);
                const details = alias
                  ? `${t("modelPricing.aliases.target")} → ${alias}`
                  : pricing && record
                    ? `${source} · ${formatDate(record.updated_at)}`
                    : missing.data?.sources?.[model]
                        ?.map((source) => `${source.provider_name} / ${source.channel_name}`)
                        .join(" · ");
                return (
                  <DataListDetails
                    title={model}
                    leading={<ModelIcon model={model} className="size-4 shrink-0" />}
                    subtitle={pricing && price && !alias ? <PriceSummary record={price} /> : details}
                    value={
                      pricing &&
                      record &&
                      (!record.enabled
                        ? t("common.disabled")
                        : !isApplicable(record)
                          ? t(
                              record.retired
                                ? "modelPricing.retired"
                                : "modelPricing.incomplete",
                            )
                          : null)
                    }
                  >
                    <DataListCell primary className={pricing ? undefined : "max-md:hidden"}>
                      <div className="hidden items-start gap-2 md:flex">
                        <ModelIcon model={model} className="mt-0.5 size-4 shrink-0" />
                        <span className="min-w-0 font-mono font-medium [overflow-wrap:anywhere]">
                          {model}
                        </span>
                      </div>
                      {details && (
                        <p
                          title={pricing && record ? formatDateTime(record.updated_at) : undefined}
                          className="text-muted-foreground [overflow-wrap:anywhere] md:mt-1 md:pl-6"
                        >
                          {details}
                        </p>
                      )}
                    </DataListCell>
                    {pricing && record && price && (
                      <>
                        <DataListCell label={t("modelPricing.mode", "Mode")}>
                          <span className="inline-flex flex-wrap items-center gap-1.5">
                            <span>{t(MODE_LABELS[modeOf(price.sheet)])}</span>
                            {price.quote?.multipliers.map(
                              ({ factor }, index) => (
                                <Badge key={index} variant="outline">
                                  {describeFactor(factor, t)}
                                </Badge>
                              ),
                            )}
                          </span>
                        </DataListCell>
                        <DataListCell label={t("modelPricing.inputPrice", "Input $/1M")} align="end">
                          <PriceCell record={price} side="input" />
                        </DataListCell>
                        <DataListCell label={t("modelPricing.outputPrice", "Output $/1M")} align="end">
                          <PriceCell record={price} side="output" />
                        </DataListCell>
                        <DataListCell label={t("modelPricing.status", "Status")}>
                          <PriceStatus record={record} />
                        </DataListCell>
                      </>
                    )}
                    {pricing && !record && <>
                      <DataListCell label={t("modelPricing.mode")}>—</DataListCell>
                      <DataListCell label={t("modelPricing.inputPrice")} align="end">—</DataListCell>
                      <DataListCell label={t("modelPricing.outputPrice")} align="end">—</DataListCell>
                      <DataListCell label={t("modelPricing.status")}><StatusBadge variant="warning">{t("modelPricing.incomplete")}</StatusBadge></DataListCell>
                    </>}
                    <DataListActions>
                      <RowAction
                        label={
                          pricing
                            ? t("common.editItem", { name: targetId })
                            : `${t("modelPricing.setPrice")}: ${targetId}`
                        }
                        onClick={() =>
                          setEditorTarget(
                            record
                              ? { mode: "edit", modelId: targetId, record }
                              : { mode: "create", modelId: targetId, record: null },
                          )
                        }
                      >
                        {pricing ? <Pencil /> : <CircleDollarSign />}
                      </RowAction>
                      {pricing && canDelete && !alias && (
                        <RowAction
                          destructive
                          label={t("common.deleteItem", { name: model })}
                          onClick={() => setDeleteTarget(record)}
                        >
                          <Trash2 />
                        </RowAction>
                      )}
                    </DataListActions>
                  </DataListDetails>
                );
              }}
            </VirtualDataList>
          )}
        </DataTableShell>
      )}
    </>
  );
}
