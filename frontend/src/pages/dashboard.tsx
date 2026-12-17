import { useCallback, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { useAuth } from "@/hooks/use-auth";
import {
  useApiKeys,
  useDashboardAnalytics,
  useDashboardPerformance,
  usePublicSettings,
  useRechargeChannels,
} from "@/lib/swr";
import {
  readStoredUsageWindow,
  storeUsageWindow,
  USAGE_WINDOW_QUERY,
  type UsageWindow,
} from "@/lib/usage-window";
import { PanelErrorBoundary } from "@/components/ui/error-boundary";
import { PageWrapper, motion, transitions } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { Skeleton } from "@/components/ui/skeleton";
import { AccountStrip } from "./dashboard/account-strip";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { aggregateModelUsage, modelColors } from "./dashboard/utils";
import { UsageChartPanel } from "./dashboard/usage-chart";
import { RecentUsagePanel } from "./dashboard/recent-usage";
import { ApiInfoPanel } from "./dashboard/api-info-panel";
import { PerformancePanel } from "./dashboard/performance-panel";

const ACCOUNT_OVERVIEW_QUERY = USAGE_WINDOW_QUERY["24h"];
const USAGE_REFRESH_INTERVAL_MS = 60000;

function GreetingSkeleton() {
  return (
    <div className="flex flex-col gap-2">
      <Skeleton className="h-9 w-64" />
    </div>
  );
}

export function DashboardPage() {
  const { t } = useTranslation();
  const { user, refreshUser } = useAuth();

  const [usageWindow, setUsageWindowState] = useState<UsageWindow>(readStoredUsageWindow);
  const setUsageWindow = useCallback((next: UsageWindow) => {
    storeUsageWindow(next);
    setUsageWindowState(next);
  }, []);

  const usageQuery = USAGE_WINDOW_QUERY[usageWindow];
  // keepPreviousData: a window switch keeps showing the previous payload until
  // the new one resolves (DH-12b) instead of flashing a skeleton.
  const {
    data: usageAnalytics,
    error: usageError,
    isLoading: usageLoading,
    isValidating: usageValidating,
    mutate: retryUsage,
  } = useDashboardAnalytics(usageQuery.buckets, usageQuery.rangeHours, {
    keepPreviousData: true,
    refreshInterval: USAGE_REFRESH_INTERVAL_MS,
  });
  const {
    data: accountAnalytics,
    error: accountError,
    isLoading: accountAnalyticsLoading,
    isValidating: accountValidating,
    mutate: retryAccount,
  } = useDashboardAnalytics(ACCOUNT_OVERVIEW_QUERY.buckets, ACCOUNT_OVERVIEW_QUERY.rangeHours, {
    refreshInterval: USAGE_REFRESH_INTERVAL_MS,
  });
  const {
    data: publicSettings,
    error: settingsError,
    isLoading: publicSettingsLoading,
    isValidating: settingsValidating,
    mutate: retrySettings,
  } = usePublicSettings();
  const {
    data: performance,
    error: performanceError,
    isLoading: performanceLoading,
    isValidating: performanceValidating,
    mutate: retryPerformance,
  } = useDashboardPerformance();
  const { data: apiKeys } = useApiKeys();
  const { data: rechargeChannels } = useRechargeChannels();

  const refreshUsage = useCallback(() => {
    void retryUsage();
    void retryAccount();
    void refreshUser();
  }, [retryUsage, retryAccount, refreshUser]);

  const userLoading = !user;
  const canTopUp = Boolean(user) && !user?.balance_unlimited && (rechargeChannels?.length ?? 0) > 0;
  const hasAnyRequest = usageAnalytics?.has_any_request ?? accountAnalytics?.has_any_request;
  const usageRows = useMemo(() => aggregateModelUsage(usageAnalytics), [usageAnalytics]);
  const colors = useMemo(() => modelColors(usageRows.map((row) => row.model)), [usageRows]);
  const showUsage = hasAnyRequest !== false || Boolean(usageError);
  const showRecent = showUsage && (usageRows.length > 0 || (usageLoading && usageAnalytics === undefined));

  return (
    <PageWrapper className="flex min-h-0 flex-col gap-4 pb-6">
      <motion.header
        initial={{ opacity: 0, y: -12 }}
        animate={{ opacity: 1, y: 0 }}
        transition={transitions.normal}
        className="shrink-0"
      >
        {userLoading ? (
          <GreetingSkeleton />
        ) : (
          <PageHeader
            title={t("dashboard.greeting", { username: user?.username })}
            actions={
              apiKeys?.length === 0 ? (
                <Button asChild variant="primary">
                  <Link to="/dashboard/tokens" state={{ createKey: true }}>
                    {t("apiKeys.createKey")}
                  </Link>
                </Button>
              ) : null
            }
          />
        )}
      </motion.header>

      <PanelErrorBoundary>
        <AccountStrip
          user={user}
          analytics={accountAnalytics}
          canTopUp={canTopUp}
          failed={Boolean(accountError)}
          onRetry={retryAccount}
          retrying={accountValidating}
          loading={userLoading || (accountAnalyticsLoading && accountAnalytics === undefined)}
        />
      </PanelErrorBoundary>

      {showUsage && (
        <PanelErrorBoundary>
          <UsageChartPanel
            colors={colors}
            analytics={usageAnalytics}
            failed={Boolean(usageError)}
            onRetry={retryUsage}
            retrying={usageValidating}
            loading={usageLoading && !usageAnalytics}
            pending={usageLoading && usageAnalytics !== undefined}
            window={usageWindow}
            onWindowChange={setUsageWindow}
            onRefresh={refreshUsage}
          />
        </PanelErrorBoundary>
      )}

      <section className={showRecent ? "grid min-h-0 items-stretch gap-4 lg:grid-cols-3" : "min-w-0"}>
        {showRecent && (
          <div className="min-h-0 min-w-0 lg:col-span-2">
            <PanelErrorBoundary>
              <RecentUsagePanel
                analytics={usageAnalytics}
                username={user?.username}
                isAdmin={user?.role === "admin" || user?.role === "super_admin"}
                failed={Boolean(usageError)}
                onRetry={retryUsage}
                retrying={usageValidating}
                loading={usageLoading && !usageAnalytics}
                pending={usageLoading && usageAnalytics !== undefined}
                window={usageWindow}
                rows={usageRows}
                colors={colors}
              />
            </PanelErrorBoundary>
          </div>
        )}
        <div className="min-h-0 min-w-0">
          <PanelErrorBoundary>
            <ApiInfoPanel
              settings={publicSettings}
              loading={publicSettingsLoading}
              failed={Boolean(settingsError)}
              onRetry={retrySettings}
              retrying={settingsValidating}
            />
          </PanelErrorBoundary>
        </div>
      </section>

      <PanelErrorBoundary>
        <PerformancePanel
          data={performance}
          loading={performanceLoading}
          failed={Boolean(performanceError)}
          onRetry={retryPerformance}
          retrying={performanceValidating}
        />
      </PanelErrorBoundary>
    </PageWrapper>
  );
}
