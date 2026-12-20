import { useState } from "react";
import { useTranslation } from "react-i18next";
import useSWR from "swr";
import { Link } from "react-router-dom";
import { ArrowLeft, ArrowUpRight, ChevronLeft, ChevronRight } from "lucide-react";
import { api, type UsageDrilldown, type UsagePage } from "@/lib/api";
import { formatNanoUsd } from "@/lib/exact-decimal";
import { ModelBadge } from "@/components/ModelBadge";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { EmptyState } from "@/components/ui/empty-state";
import { QueryError } from "@/components/ui/query-error";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { Skeleton } from "@/components/ui/skeleton";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Linked, Plot } from "./plots";
import { num, pct, short, stamp, swatches, usd } from "./utils";

export interface Detail {
  title: string;
  filters: UsageDrilldown;
  sessionRange?: UsageDrilldown;
}
const metrics = ["cumulativeCost", "inputLength", "cache", "ttft", "ttfb"] as const;

function formatLatency(ms: number | null | undefined) {
  return ms != null && Number.isFinite(ms) ? `${(ms / 1000).toFixed(2)} s` : "—";
}

function SessionChart({ series }: { series: UsagePage["series"] }) {
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const [mode, setMode] = useState<(typeof metrics)[number]>(metrics[0]);
  const cost = mode === "cumulativeCost";
  const latency = mode === "ttft" || mode === "ttfb";
  const values = series.map((r) => {
    if (cost) return Number(r.cumulative) / 1e9;
    if (mode === "inputLength") return r.input ?? NaN;
    if (mode === "cache") return r.input && r.read != null ? r.read / r.input : NaN;
    return r[mode] ?? NaN;
  });
  const format = cost ? (v: number) => usd(v, 4) : latency ? formatLatency : mode === "cache" ? pct : short;
  return (
    <Linked>
      <div className="sessionPlot min-w-0 space-y-3">
        <div className="overflow-x-auto">
          <SegmentedControl
            value={mode}
            options={metrics}
            label={(v) => t(v)}
            ariaLabel={t("metric")}
            onChange={setMode}
          />
        </div>
        {values.some(Number.isFinite) ? (
          <Plot
            id={t(mode)}
            small
            series={[{ name: t(mode), values, color: swatches[0] }]}
            axis={(i, full) => `#${series[i].ordinal}${full ? " · " + stamp(series[i].at) : ""}`}
            format={format}
            tick={cost ? (v) => "$" + Number(v.toPrecision(3)) : latency ? (v) => `${+(v / 1000).toFixed(3)}s` : short}
            kind={cost ? "area" : "line"}
            ratio={mode === "cache"}
          />
        ) : (
          <EmptyState variant="inline" title={t("noData")} />
        )}
      </div>
    </Linked>
  );
}

export function UsageDialog({
  detail,
  names,
  userId,
  close,
}: {
  detail: Detail;
  names: Map<string, string>;
  userId: string;
  close: () => void;
}) {
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const [nested, setNested] = useState<Detail>();
  const [page, setPage] = useState(0);
  const [onlyFailed, setOnlyFailed] = useState(!!detail.filters.failed);
  const { title, filters } = nested ?? detail;
  const session = !!filters.session;
  const query = { ...filters, failed: onlyFailed };
  const { data, error, isValidating, mutate } = useSWR(["usage-requests", userId, query, page], () =>
    api.getUsageRequests(query, page),
  );
  const first = useSWR(
    session && page !== 0 ? ["usage-requests", userId, query, 0] : null,
    () => api.getUsageRequests(query, 0),
    { revalidateIfStale: false },
  );
  const series = page ? first.data?.series : data?.series;
  const pages = Math.max(1, Math.ceil((data?.calls ?? 0) / 12));
  function navigate(next?: Detail) {
    setNested(next);
    setPage(0);
    setOnlyFailed(!!(next ?? detail).filters.failed);
  }
  return (
    <Dialog
      open
      onOpenChange={(v) => {
        if (!v) close();
      }}
    >
      <DialogContent
        aria-describedby={undefined}
        className="usage-home max-h-[90dvh] max-w-4xl overflow-hidden p-4 sm:p-6"
      >
        <DialogHeader>
          <DialogTitle className="row">
            {nested && (
              <Button size="icon" variant="ghost" aria-label={t("back")} onClick={() => navigate()}>
                <ArrowLeft />
              </Button>
            )}
            {t(session ? "sessionDetails" : "requests")}
          </DialogTitle>
        </DialogHeader>
        <div className="min-h-0 overflow-y-auto overscroll-contain text-sm">
          <div className="grid min-w-0 gap-4">
            <div className="sectionHead">
              <div className="min-w-0">
                <strong className="break-all">{title}</strong>
                {data && (
                  <p className="sub">
                    {t("requestCount", { n: num(data.calls) })} · {formatNanoUsd(data.cost, 4)} ·{" "}
                    {t("failures", { n: num(data.errors) })}
                  </p>
                )}
              </div>
              <SegmentedControl
                value={onlyFailed ? "failedOnly" : "allRequests"}
                options={["allRequests", "failedOnly"]}
                onChange={(v) => {
                  setOnlyFailed(v === "failedOnly");
                  setPage(0);
                }}
                label={(v) => t(v)}
                ariaLabel={t("status")}
              />
            </div>
            {error ? (
              <QueryError onRetry={mutate} retrying={isValidating} />
            ) : !data ? (
              <Skeleton className="h-64 w-full" />
            ) : data.rows.length ? (
              <>
                {session && series?.length ? <SessionChart series={series} /> : null}
                <Table className="usageTable logs">
                  <TableHeader>
                    <TableRow>
                      <TableHead>{t("time")}</TableHead>
                      <TableHead>{t("modelLabel")}</TableHead>
                      <TableHead className="col3">{t("keyLabel")}</TableHead>
                      <TableHead className="col4">{t("tokens")}</TableHead>
                      <TableHead className="col6">{t("ttft")} / {t("ttfb")}</TableHead>
                      <TableHead>{t("cost")}</TableHead>
                      {!session && <TableHead>{t("session")}</TableHead>}
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {data.rows.map((row) => (
                      <TableRow key={row.id}>
                        <TableCell>
                          {row.request_id ? (
                            <Link
                              title={row.request_id}
                              to={`/dashboard/logs?q=${encodeURIComponent(row.request_id)}`}
                              className="text-primary hover:underline"
                            >
                              {stamp(row.at)}
                            </Link>
                          ) : (
                            stamp(row.at)
                          )}
                        </TableCell>
                        <TableCell>
                          <ModelBadge
                            model={row.model}
                            className="max-sm:max-w-[8.5rem] max-sm:px-1 max-sm:text-[11px]"
                          />
                        </TableCell>
                        <TableCell className="col3">{names.get(row.key)}</TableCell>
                        <TableCell className="col4">
                          {row.input == null && row.output == null
                            ? "—"
                            : short((row.input ?? 0) + (row.output ?? 0))}
                        </TableCell>
                        <TableCell className="col6">
                          {formatLatency(row.ttft)} / {formatLatency(row.ttfb)}
                        </TableCell>
                        <TableCell>
                          {row.status !== "success" ? (
                            <span className="text-warning">
                              {t(row.status === "client_gone" ? "cancelled" : "failed")}
                            </span>
                          ) : (
                            formatNanoUsd(row.cost, 4)
                          )}
                        </TableCell>
                        {!session && (
                          <TableCell>
                            {row.session ? (
                              <Button
                                variant="ghost"
                                size="icon"
                                title={row.session}
                                aria-label={t("sessionDetails")}
                                onClick={() =>
                                  navigate({
                                    title: row.session!,
                                    filters: {
                                      ...(detail.sessionRange ?? filters),
                                      session: row.session!,
                                      key: row.key,
                                    },
                                  })
                                }
                              >
                                <ArrowUpRight />
                              </Button>
                            ) : (
                              "—"
                            )}
                          </TableCell>
                        )}
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </>
            ) : (
              <EmptyState variant="inline" title={t("empty")} />
            )}
            {(page > 0 || pages > 1) && (
              <div className="row justify-end">
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={t("prevPage")}
                  disabled={!page}
                  onClick={() => setPage(page - 1)}
                >
                  <ChevronLeft />
                </Button>
                {page + 1} / {num(pages)}
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={t("nextPage")}
                  disabled={page + 1 >= pages}
                  onClick={() => setPage(page + 1)}
                >
                  <ChevronRight />
                </Button>
              </div>
            )}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
