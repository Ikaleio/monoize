import { useMemo, useState, type MouseEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
  Link,
  useLocation,
  useNavigate,
  useParams,
  useSearchParams,
} from "react-router-dom";
import { SWRConfig } from "swr";
import { ArrowLeft } from "lucide-react";
import { Card } from "@/components/ui/card";
import { EmptyState } from "@/components/ui/empty-state";
import { Label } from "@/components/ui/label";
import { PageWrapper } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { QueryError } from "@/components/ui/query-error";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { DashboardApiError } from "@/lib/api";
import type {
  CaptureAttempt,
  CaptureDetail,
  CaptureTarget,
} from "@/lib/request-capture-types";
import { useRequestCapture } from "@/lib/request-captures";
import { useProviders, useRequestLogs } from "@/lib/swr";
import { AttemptPicker } from "./request-capture/attempt-picker";
import {
  CaptureActions,
  CaptureSummary,
} from "./request-capture/capture-summary";
import { RawTab } from "./request-capture/raw-tab";
import { RequestTab } from "./request-capture/request-tab";
import { ResponseTab } from "./request-capture/response-tab";
import { MarkdownContext } from "./request-capture/markdown-context";
import {
  CAPTURE_TABS,
  CaptureTargetContext,
  FROM_LOG_LIST,
  useCaptureView,
} from "./request-capture/use-capture-view";
import { readableRoute, routeNames } from "./request-logs/utils";

const ONCE = { revalidateOnFocus: false, revalidateOnReconnect: false };

/** Loaded texts can be large. Their cache lives as long as the page. */
const pageCache = { provider: () => new Map() };

function BackLink() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { state } = useLocation();
  // The step back restores the filters and the position. A new tab has no such step.
  const goBack = (event: MouseEvent) => {
    const plain =
      event.button === 0 &&
      !(event.metaKey || event.ctrlKey || event.shiftKey || event.altKey);
    if (!plain || !(state as Partial<typeof FROM_LOG_LIST> | null)?.fromLogList)
      return;
    event.preventDefault();
    void navigate(-1);
  };
  return (
    <Link
      to="/dashboard/logs"
      onClick={goBack}
      className="inline-flex w-fit items-center gap-2 rounded-sm text-sm text-muted-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    >
      <ArrowLeft aria-hidden="true" className="size-4" />
      {t("capture.back")}
    </Link>
  );
}

function CaptureSkeleton() {
  const { t } = useTranslation();
  return (
    <div role="status" aria-busy="true" className="space-y-4">
      <span className="sr-only">{t("common.loading")}</span>
      <Card className="space-y-4 p-4">
        <Skeleton className="h-6 w-64 max-w-full" />
        <div className="grid grid-cols-2 gap-x-6 gap-y-3 sm:grid-cols-4">
          {Array.from({ length: 8 }, (_, index) => (
            <Skeleton key={index} className="h-9" />
          ))}
        </div>
      </Card>
      <Skeleton className="h-9 w-64" />
      <div className="grid gap-4 md:grid-cols-2">
        <Skeleton className="h-80" />
        <Skeleton className="h-80" />
      </div>
    </div>
  );
}

function CaptureContent({ detail }: { detail: CaptureDetail }) {
  const { t } = useTranslation();
  const view = useCaptureView(detail);
  const [rendered, setRendered] = useState(false);
  const { attempt, call } = view;
  // The log row knows the names of deleted channels and the model of protocols without one in the body.
  const { data: logs } = useRequestLogs(
    10,
    { request_id: detail.request_id },
    ONCE,
  );
  const { data: providers } = useProviders(ONCE, detail.has_upstream);
  const log = logs?.data.find(({ user }) => user.id === detail.owner.id);
  const names = useMemo(() => routeNames(providers), [providers]);
  const routeName = ({ provider_id, channel_id }: CaptureAttempt) =>
    readableRoute(log, names, provider_id, channel_id) ??
    [provider_id, channel_id].filter(Boolean).join("/");

  return (
    <div className="space-y-4">
      <CaptureSummary detail={detail} logModel={log?.model} />
      {attempt ? (
        <AttemptPicker
          attempts={detail.attempts}
          attempt={attempt}
          call={call}
          routeName={routeName}
          onAttempt={view.setAttempt}
          onCall={view.setCall}
        />
      ) : null}
      <SWRConfig value={pageCache}>
        <Tabs value={view.tab} onValueChange={view.setTab}>
          <div className="flex items-center justify-between gap-3">
            <TabsList className="max-sm:grid max-sm:h-11 max-sm:flex-1 max-sm:grid-cols-3">
              {CAPTURE_TABS.map((tab) => (
                <TabsTrigger key={tab} value={tab} className="max-sm:h-full">
                  {t(`capture.tab.${tab}`)}
                </TabsTrigger>
              ))}
            </TabsList>
            {view.tab !== "raw" ? (
              <Label className="flex min-h-9 items-center gap-2 text-xs font-normal sm:text-sm">
                Markdown
                <Switch checked={rendered} onCheckedChange={setRendered} />
              </Label>
            ) : null}
          </div>
          <TabsContent value="request" className="mt-4">
            <MarkdownContext.Provider value={rendered}>
              <RequestTab
                key={call?.number}
                detail={detail}
                attempt={attempt}
                call={call}
              />
            </MarkdownContext.Provider>
          </TabsContent>
          <TabsContent value="response" className="mt-4">
            <ResponseTab
              detail={detail}
              attempt={attempt}
              call={call}
              rendered={rendered}
            />
          </TabsContent>
          <TabsContent value="raw" className="mt-4">
            <RawTab
              detail={detail}
              call={call}
              lanes={view.lanes}
              lane={view.lane}
              onLane={view.setLane}
            />
          </TabsContent>
        </Tabs>
      </SWRConfig>
    </div>
  );
}

function CaptureFailure({
  error,
  onRetry,
  retrying,
}: {
  error: unknown;
  onRetry: () => unknown;
  retrying: boolean;
}) {
  const { t } = useTranslation();
  const code = error instanceof DashboardApiError ? error.code : null;
  if (code === "capture_not_found" || code === "capture_unreadable") {
    return (
      <EmptyState
        title={t(`capture.failure.${code}`)}
        description={t(`apiErrors.${code}`)}
      />
    );
  }
  return <QueryError onRetry={onRetry} retrying={retrying} />;
}

export function RequestCapturePage() {
  const { t } = useTranslation();
  const { requestId = "" } = useParams();
  const [params] = useSearchParams();
  const userId = params.get("user_id");
  const { data, error, isValidating, mutate } = useRequestCapture(
    requestId,
    userId,
  );
  // A capture that expired since the last visit must not stay on screen.
  const detail = error ? undefined : data;
  const target = useMemo<CaptureTarget | null>(
    () =>
      detail
        ? {
            requestId: detail.request_id,
            id: detail.id,
            userId: detail.owner.id,
          }
        : null,
    [detail],
  );
  let content: ReactNode = <CaptureSkeleton />;
  if (detail) content = <CaptureContent key={detail.id} detail={detail} />;
  else if (error)
    content = (
      <CaptureFailure
        error={error}
        onRetry={() => mutate()}
        retrying={isValidating}
      />
    );

  return (
    <CaptureTargetContext.Provider value={target}>
      <PageWrapper instant className="space-y-4 pb-6">
        <BackLink />
        <PageHeader
          title={t("capture.title")}
          actions={
            detail ? <CaptureActions detail={detail} userId={userId} /> : null
          }
        />
        {content}
      </PageWrapper>
    </CaptureTargetContext.Provider>
  );
}
