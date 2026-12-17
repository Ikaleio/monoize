import { QueryError, type QueryErrorProps } from "@/components/ui/query-error";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { useAuth } from "@/hooks/use-auth";
import { useReducedMotion } from "framer-motion";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { EmptyState } from "@/components/ui/empty-state";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { motion, springs, transitions } from "@/components/ui/motion";
import type {
  DashboardPerformance,
  DashboardPerformanceBrick,
  DashboardPerformanceBrickStatus,
} from "@/lib/api";
import { formatPerformanceBrickRange } from "@/lib/performance-time";
import { cn } from "@/lib/utils";

interface PerformancePanelProps extends QueryErrorProps {
  failed?: boolean;
  data: DashboardPerformance | undefined;
  loading?: boolean;
}

const MotionTableRow = motion.create(TableRow);

const BRICK_STATUSES: DashboardPerformanceBrickStatus[] = [
  "up",
  "degraded",
  "down",
  "empty",
];

function brickClass(status: DashboardPerformanceBrickStatus): string {
  switch (status) {
    case "up":
      return "bg-success";
    case "degraded":
      return "bg-warning";
    case "down":
      return "bg-destructive";
    case "empty":
    default:
      return "bg-muted";
  }
}

function formatTtft(ms: number | null | undefined): string {
  if (ms == null || !Number.isFinite(ms)) return "—";
  const rounded = Math.round(ms * 10) / 10;
  return `${rounded.toFixed(1).replace(/\.0$/, "")} ms`;
}

function formatTps(tps: number | null | undefined): string {
  if (tps == null || !Number.isFinite(tps)) return "—";
  return `${tps.toFixed(2)} t/s`;
}

function UptimeBricks({
  bricks,
  label,
  brickCount,
  timeFrom,
  timeTo,
}: {
  bricks: DashboardPerformanceBrick[];
  label: string;
  brickCount: number;
  timeFrom: string;
  timeTo: string;
}) {
  const { t, i18n } = useTranslation();
  const ordered = [...bricks].sort((a, b) => a.index - b.index);

  return (
    <TooltipProvider delayDuration={200}>
      <div
        className="flex min-w-0 flex-1 items-center gap-0.5"
        role="img"
        aria-label={t(
          "dashboard.performance.uptimeAria",
          "Uptime for {{name}}",
          {
            name: label,
          },
        )}
      >
        {ordered.map((brick) => {
          const timeRange = formatPerformanceBrickRange(
            brick.index,
            brickCount,
            timeFrom,
            timeTo,
            i18n.language,
          );
          return (
            <Tooltip key={brick.index}>
              <TooltipTrigger asChild>
                <span
                  className={cn(
                    "h-3 min-w-0 flex-1 rounded-sm md:min-w-1.5",
                    brickClass(brick.status),
                  )}
                />
              </TooltipTrigger>
              <TooltipContent side="top" className="text-xs">
                {t(
                  `dashboard.performance.status.${brick.status}`,
                  brick.status,
                )}
                {timeRange ? ` · ${timeRange}` : null}
              </TooltipContent>
            </Tooltip>
          );
        })}
      </div>
    </TooltipProvider>
  );
}

function PerfRow({
  name,
  bricks,
  avgTtft,
  avgTps,
  index,
  brickCount,
  timeFrom,
  timeTo,
}: {
  name: string;
  bricks: DashboardPerformanceBrick[];
  avgTtft: number | null;
  avgTps: number | null;
  index: number;
  brickCount: number;
  timeFrom: string;
  timeTo: string;
}) {
  const reduceMotion = useReducedMotion();
  const { t } = useTranslation();
  return (
    <MotionTableRow
      className="max-md:grid max-md:grid-cols-2 max-md:gap-2 max-md:p-3 max-md:[&_td]:p-0"
      initial={reduceMotion ? { opacity: 0 } : { opacity: 0, y: 10 }}
      animate={{ opacity: 1, y: 0 }}
      transition={
        reduceMotion
          ? { duration: 0 }
          : { delay: 0.04 * index, ...springs.smooth }
      }
    >
      <TableCell className="text-left max-md:col-span-2 md:w-64">
        <span
          className="block truncate font-mono text-xs font-medium"
          title={name}
        >
          {name}
        </span>
      </TableCell>
      <TableCell className="text-left max-md:col-span-2">
        <UptimeBricks
          bricks={bricks}
          label={name}
          brickCount={brickCount}
          timeFrom={timeFrom}
          timeTo={timeTo}
        />
      </TableCell>
      <TableCell className="font-mono text-xs tabular-nums md:w-32 md:text-right">
        <span className="mr-1 font-sans text-muted-foreground md:hidden">{t("dashboard.performance.avgTtft")}</span>
        {formatTtft(avgTtft)}
      </TableCell>
      <TableCell className="text-right font-mono text-xs tabular-nums md:w-32">
        <span className="mr-1 font-sans text-muted-foreground md:hidden">{t("dashboard.performance.avgTps")}</span>
        {formatTps(avgTps)}
      </TableCell>
    </MotionTableRow>
  );
}

export function PerformancePanel({
  data,
  loading,
  failed,
  onRetry,
  retrying,
}: PerformancePanelProps) {
  const { t } = useTranslation();
  const { user } = useAuth();
  const isAdmin = user?.role === "admin" || user?.role === "super_admin";
  const groups = data?.groups ?? [];
  const models = data?.models ?? [];
  const brickCount = data?.brick_count ?? 0;
  const timeFrom = data?.time_from ?? "";
  const timeTo = data?.time_to ?? "";
  const empty = groups.length === 0 && models.length === 0;

  // DH-9d: unconfigured targets are an admin concern only.
  if (data !== undefined && empty && !isAdmin) return null;

  return (
    <motion.div
      initial={{ opacity: 0, y: 18 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ delay: 0.26, ...transitions.normal }}
    >
      <Card>
        <CardHeader className="flex flex-col gap-1 p-4 pb-2">
          <CardTitle className="text-balance text-base font-semibold leading-none tracking-tight">
            {t("dashboard.performance.title", "Performance")}
          </CardTitle>
          <p className="text-pretty text-sm leading-relaxed text-muted-foreground">
            {t(
              "dashboard.performance.subtitle",
              "Availability, time to first token, and output speed over the last 24 hours",
            )}
          </p>
          {!empty ? (
            <ul className="flex flex-wrap gap-x-3 gap-y-1 pt-1">
              {BRICK_STATUSES.map((status) => (
                <li
                  key={status}
                  className="flex items-center gap-1.5 text-xs text-muted-foreground"
                >
                  <span
                    className={cn("size-2.5 rounded-sm", brickClass(status))}
                    aria-hidden="true"
                  />
                  {t(`dashboard.performance.status.${status}`, status)}
                </li>
              ))}
            </ul>
          ) : null}
        </CardHeader>
        <CardContent className="flex flex-col gap-2 p-4 pt-2">
          {failed && (
            <QueryError
              onRetry={onRetry}
              retrying={retrying}
              stale={data !== undefined}
            />
          )}
          {failed && data === undefined ? null : loading &&
            data === undefined ? (
            <div className="flex flex-col gap-2">
              {Array.from({ length: 3 }).map((_, i) => (
                <Skeleton key={i} className="h-12 w-full" />
              ))}
            </div>
          ) : empty ? (
            <EmptyState variant="inline"
              title={t(
                "dashboard.performance.empty",
                "Performance targets are not configured",
              )}
              description={t(
                "dashboard.performance.emptyDescription",
                "Select the groups and models to monitor in system settings.",
              )}
              action={
                <Button asChild variant="outline">
                  <Link to="/dashboard/admin-settings?setting=dashboard_performance_targets">
                    {t("dashboard.performance.configure", "Configure performance targets")}
                  </Link>
                </Button>
              }
              className="py-8"
            />
          ) : (
            <div className="overflow-hidden rounded-lg border">
              <Table className="table-fixed max-md:block md:min-w-[48rem]">
                <TableHeader className="max-md:sr-only">
                  <TableRow className="hover:bg-transparent">
                    <TableHead className="w-64 text-left">
                      {t("dashboard.performance.target", "Target")}
                    </TableHead>
                    <TableHead className="text-left">
                      {t(
                        "dashboard.performance.availability",
                        "Availability (24h)",
                      )}
                    </TableHead>
                    <TableHead className="w-32 text-right">
                      {t("dashboard.performance.avgTtft", "First token")}
                    </TableHead>
                    <TableHead className="w-32 text-right">
                      {t("dashboard.performance.avgTps", "Output speed")}
                    </TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody className="max-md:block">
                  {groups.map((group, index) => (
                    <PerfRow
                      key={`group-${group.id}`}
                      name={group.name || group.id}
                      bricks={group.bricks}
                      avgTtft={group.avg_ttft_ms}
                      avgTps={group.avg_tps}
                      index={index}
                      brickCount={brickCount}
                      timeFrom={timeFrom}
                      timeTo={timeTo}
                    />
                  ))}
                  {models.map((model, index) => (
                    <PerfRow
                      key={`model-${model.id}`}
                      name={model.id}
                      bricks={model.bricks}
                      avgTtft={model.avg_ttft_ms}
                      avgTps={model.avg_tps}
                      index={groups.length + index}
                      brickCount={brickCount}
                      timeFrom={timeFrom}
                      timeTo={timeTo}
                    />
                  ))}
                </TableBody>
              </Table>
            </div>
          )}
        </CardContent>
      </Card>
    </motion.div>
  );
}
