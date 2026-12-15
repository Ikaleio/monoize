import { QueryError, type QueryErrorProps } from "@/components/ui/query-error";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Skeleton } from "@/components/ui/skeleton";
import { motion, transitions } from "@/components/ui/motion";
import { cn } from "@/lib/utils";
import type { DashboardAnalytics } from "@/lib/api";
import type { UsageWindow } from "@/lib/usage-window";
import {
  aggregateModelUsage,
  formatCacheHit,
  formatCharge,
  formatCompactTokens,
} from "./utils";

interface RecentUsagePanelProps extends QueryErrorProps {
  failed?: boolean;
  analytics: DashboardAnalytics | undefined;
  colors: ReadonlyMap<string, string>;
  username: string | undefined;
  isAdmin: boolean;
  /** First load with no data for the panel (DH-12a): show skeleton. */
  loading?: boolean;
  /** Fetching another window while previous data is shown (DH-12b): dim only. */
  pending?: boolean;
  window: UsageWindow;
  rows: ReturnType<typeof aggregateModelUsage>;
}

export function RecentUsagePanel({
  analytics,
  colors,
  username,
  isAdmin,
  loading,
  pending,
  window,
  rows,
  failed,
  onRetry,
  retrying,
}: RecentUsagePanelProps) {
  const { t } = useTranslation();
  const windowName = t(`dashboard.usage.windowName.${window}`);
  const logsParams = new URLSearchParams({ range: window });
  if (isAdmin && username) logsParams.set("username", username);

  return (
    <motion.div
      initial={{ opacity: 0, y: 18 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ delay: 0.18, ...transitions.normal }}
      className="h-full min-h-0"
    >
      <Card className="flex h-full max-h-[32rem] min-h-0 flex-col">
        <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-3 p-4 pb-2">
          <CardTitle>{t("dashboard.recentUsage.title")} · {windowName}</CardTitle>
          <Button asChild variant="outline">
            <Link to={`/dashboard/logs?${logsParams.toString()}`}>
              {t("dashboard.recentUsage.viewLogs", "View logs")}
            </Link>
          </Button>
        </CardHeader>
        <CardContent
          className={cn(
            "flex min-h-0 flex-1 flex-col overflow-hidden p-4 pt-2 transition-opacity",
            pending && "opacity-60",
          )}
        >
          {failed && (
            <QueryError
              onRetry={onRetry}
              retrying={retrying}
              stale={analytics !== undefined}
            />
          )}
          {failed && analytics === undefined ? null : loading &&
            analytics === undefined ? (
            <div className="flex flex-col gap-2">
              {Array.from({ length: 5 }).map((_, i) => (
                <Skeleton key={i} className="h-8 w-full" />
              ))}
            </div>
          ) : (
            <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain scrollbar-gutter-stable rounded-md border">
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>
                      {t("dashboard.recentUsage.model", "Model")}
                    </TableHead>
                    <TableHead className="text-right">
                      {t("dashboard.recentUsage.tokens", "Tokens")}
                    </TableHead>
                    <TableHead className="text-right">
                      {t("dashboard.recentUsage.cacheHit", "Cache hit")}
                    </TableHead>
                    <TableHead className="text-right">
                      {t("dashboard.recentUsage.charge", "Charge")}
                    </TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {rows.map((row) => (
                    <TableRow key={row.model}>
                      <TableCell>
                        <div className="flex min-w-0 items-center gap-2">
                          <span
                            className="h-2 w-2 shrink-0 rounded-sm"
                            style={{ backgroundColor: colors.get(row.model) }}
                          />
                          <span
                            className="truncate font-mono text-xs"
                            title={row.model}
                          >
                            {row.model}
                          </span>
                        </div>
                      </TableCell>
                      <TableCell className="text-right font-mono text-xs tabular-nums">
                        {formatCompactTokens(row.tokens)}
                      </TableCell>
                      <TableCell className="text-right font-mono text-xs tabular-nums">
                        {formatCacheHit(row.cacheHitRate)}
                      </TableCell>
                      <TableCell className="text-right font-mono text-xs tabular-nums">
                        {formatCharge(row.chargeNano)}
                      </TableCell>
                    </TableRow>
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
