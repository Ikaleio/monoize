import { useMemo, useState } from "react";
import { CalendarDays, CodeXml, Plus, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { useAuth } from "@/hooks/use-auth";
import {
  useApiKeys,
  useBillingPlanSubscription,
  useDashboardPerformance,
  usePersonalUsage,
  usePublicSettings,
  useRechargeChannels,
} from "@/lib/swr";
import {
  day,
  localDate,
  periodFor,
  readStoredUsageWindow,
  storeUsageWindow,
  USAGE_WINDOWS,
  type CustomWindow,
  type UsageWindow,
} from "@/lib/usage-window";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { QueryError } from "@/components/ui/query-error";
import { PanelErrorBoundary } from "@/components/ui/error-boundary";
import { PageWrapper } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { Skeleton } from "@/components/ui/skeleton";
import { AccountStrip } from "./dashboard/account-strip";
import { Analytics } from "./dashboard/analytics";
import { SearchPicker } from "./dashboard/search-picker";
import { ApiInfoPanel } from "./dashboard/api-info-panel";
import { PerformancePanel } from "./dashboard/performance-panel";
import "./dashboard/dashboard.css";

function Calendar({ range, apply }: { range: UsageWindow | CustomWindow; apply: (range: CustomWindow) => void }) {
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const [open, setOpen] = useState(false);
  const custom = typeof range !== "string";
  const [start, setStart] = useState(""),
    [end, setEnd] = useState("");
  const [today, setToday] = useState("");
  const maxDate = start ? localDate(new Date(`${start}T12:00:00`).getTime() + 29 * day) : today;
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (next) {
          const now = Date.now();
          const p = periodFor(range, now);
          setToday(localDate(now));
          setStart(localDate(p.from));
          setEnd(localDate(p.to - 1));
        }
        setOpen(next);
      }}
    >
      <DialogTrigger asChild>
        <Button
          variant="outline"
          size={custom ? "default" : "icon"}
          aria-pressed={custom}
          aria-label={t("custom")}
        >
          <CalendarDays />
          {custom && `${range.start} – ${range.end}`}
        </Button>
      </DialogTrigger>
      <DialogContent aria-describedby={undefined} className="max-w-sm">
        <DialogHeader>
          <DialogTitle>{t("custom")}</DialogTitle>
        </DialogHeader>
        <form
          className="grid gap-4 text-sm"
          onSubmit={(event) => {
            event.preventDefault();
            apply({ start, end });
            setOpen(false);
          }}
        >
          <label>
            {t("start")}
            <Input type="date" required value={start} max={today} onChange={(e) => setStart(e.target.value)} />
          </label>
          <label>
            {t("end")}
            <Input
              type="date"
              required
              value={end}
              min={start}
              max={maxDate < today ? maxDate : today}
              onChange={(e) => setEnd(e.target.value)}
            />
          </label>
          <p className="text-muted-foreground">{t("rangeNote")}</p>
          <Button variant="primary">{t("apply")}</Button>
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function DashboardPage() {
  const { t } = useTranslation();
  const { user, refreshUser } = useAuth();
  const [range, setRange] = useState<UsageWindow | CustomWindow>(readStoredUsageWindow);
  const [model, setModel] = useState<string>();
  const [keyId, setKeyId] = useState<string>();
  const [inspect, select] = useState<string | null>(null);
  const { data, error, isValidating, mutate } = usePersonalUsage(user?.id, range, model, keyId);
  const { data: apiKeys } = useApiKeys();
  const { data: channels } = useRechargeChannels();
  const {
    data: plan,
    error: planError,
    mutate: reloadPlan,
    isValidating: refreshingPlan,
  } = useBillingPlanSubscription({ refreshInterval: 60000 });
  const settings = usePublicSettings();
  const performance = useDashboardPerformance();
  const names = useMemo(() => {
    const options = new Map(Object.entries(data?.keys ?? {}));
    for (const k of apiKeys ?? []) options.set(k.id, k.name);
    const seen = new Set<string>();
    const duplicate = new Set<string>();
    for (const name of options.values())
      if (name) {
        if (seen.has(name)) duplicate.add(name);
        seen.add(name);
      }
    const result = new Map<string, string>();
    for (const [id, name] of options) {
      if (!id) result.set(id, t("usageHome.noKeyId"));
      else if (name && !duplicate.has(name)) result.set(id, name);
      else result.set(id, `${name ?? t("usageHome.deletedKey")} · ${id.slice(-8)}`);
    }
    return result;
  }, [apiKeys, data?.keys, t]);
  const keyOptions = useMemo(() => Array.from(names.keys()), [names]);
  const canTopUp = !!user && !user.balance_unlimited && !!channels?.length;
  const onboarding = data?.has_any_request === false;
  const info = (
    <ApiInfoPanel
      settings={settings.data}
      loading={settings.isLoading}
      failed={!!settings.error}
      onRetry={settings.mutate}
      retrying={settings.isValidating}
    />
  );
  function choose(range: UsageWindow | CustomWindow) {
    if (typeof range === "string") storeUsageWindow(range);
    setRange(range);
  }
  function reset() {
    setModel(undefined);
    setKeyId(undefined);
    select(null);
    choose("24h");
  }
  return (
    <PageWrapper instant className="usage-home flex min-h-0 min-w-0 flex-col gap-4 pb-6">
      {user ? (
        <PageHeader
          title={t("dashboard.greeting", { username: user.username })}
          actions={
            <>
              {apiKeys?.length === 0 && (
                <Button asChild variant="primary">
                  <Link to="/dashboard/tokens" state={{ createKey: true }}>
                    <Plus className="md:hidden" aria-hidden />
                    <span className="max-md:sr-only">{t("apiKeys.createKey")}</span>
                  </Link>
                </Button>
              )}
              {!onboarding && (
                <Dialog>
                  <DialogTrigger asChild>
                    <Button variant="outline" className="max-md:size-11">
                      <CodeXml />
                      <span className="max-md:sr-only">{t("dashboard.apiInformation")}</span>
                    </Button>
                  </DialogTrigger>
                  <DialogContent aria-describedby={undefined} className="max-h-[90dvh] outline-none">
                    <DialogHeader className="shrink-0 text-left">
                      <DialogTitle>{t("dashboard.apiInformation")}</DialogTitle>
                    </DialogHeader>
                    <div className="min-h-0 overflow-y-auto">{info}</div>
                  </DialogContent>
                </Dialog>
              )}
              <Button
                variant="outline"
                size="icon"
                aria-label={t("dashboard.refreshAction")}
                disabled={isValidating}
                onClick={() => {
                  void refreshUser();
                  void reloadPlan();
                  void mutate();
                }}
              >
                <RefreshCw className={isValidating ? "animate-spin" : ""} />
              </Button>
            </>
          }
        />
      ) : (
        <Skeleton className="h-9 w-64" />
      )}
      <PanelErrorBoundary>
        {planError ? (
          <QueryError onRetry={reloadPlan} retrying={refreshingPlan} />
        ) : user && plan !== undefined ? (
          <AccountStrip user={user} plan={plan} canTopUp={canTopUp} />
        ) : (
          <Skeleton className="h-24 w-full" />
        )}
      </PanelErrorBoundary>
      {error && <QueryError onRetry={mutate} stale={!!data} retrying={isValidating} />}
      {onboarding ? (
        <PanelErrorBoundary>
          <Card>
            <CardHeader className="p-4 pb-2">
              <CardTitle className="text-base">{t("dashboard.apiInformation")}</CardTitle>
            </CardHeader>
            <CardContent className="p-4 pt-0">{info}</CardContent>
          </Card>
        </PanelErrorBoundary>
      ) : (
        <>
          <div className="sectionHead toolbar">
            <div className="row filters">
              <SearchPicker
                kind="model"
                name={t("usageHome.allModels")}
                allowAll
                value={model}
                options={data?.models ?? []}
                set={(v) => {
                  setModel(v);
                  if (inspect !== null && v) select(v);
                }}
              />
              <SearchPicker
                kind="key"
                name={t("usageHome.allKeys")}
                allowAll
                value={keyId}
                options={keyOptions}
                labels={names}
                set={setKeyId}
              />
            </div>
            <div className="row times flex-wrap">
              <SegmentedControl<UsageWindow | "">
                ariaLabel={t("dashboard.usage.timeRange")}
                options={USAGE_WINDOWS}
                value={typeof range === "string" ? range : ""}
                label={(v) => (v === "today" ? t("dashboard.usage.today") : v)}
                onChange={(v) => {
                  if (v) choose(v);
                }}
              />
              <Calendar range={range} apply={choose} />
            </div>
          </div>
          {data && user ? (
            <PanelErrorBoundary>
              <div className="flex min-w-0 flex-col gap-4" aria-busy={isValidating}>
                <Analytics
                  key={user.id}
                  data={data}
                  names={names}
                  userId={user.id}
                  inspect={inspect}
                  select={select}
                  reset={reset}
                />
              </div>
            </PanelErrorBoundary>
          ) : (
            !error && (
              <>
                <Skeleton className="h-36 w-full" />
                <Skeleton className="h-80 w-full" />
              </>
            )
          )}
        </>
      )}
      <PanelErrorBoundary>
        <PerformancePanel
          data={performance.data}
          loading={performance.isLoading}
          failed={!!performance.error}
          onRetry={performance.mutate}
          retrying={performance.isValidating}
        />
      </PanelErrorBoundary>
    </PageWrapper>
  );
}
