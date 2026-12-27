import { Badge } from "@/components/ui/badge";
import type { RequestLog } from "@/lib/request-log-types";
import { CellTooltip } from "./cell-tooltip";
import { RetryAttemptList } from "./retry-attempt-list";
import {
  computeTps,
  detectFakeStream,
  formatDuration,
  getDurationMs,
  getTtfbMs,
  getTtftMs,
  type RetryAttemptRow,
} from "./utils";

interface TimingProps {
  log: RequestLog;
  t: (key: string, options?: Record<string, unknown>) => string;
  attemptRows: RetryAttemptRow[];
}

function TimingTooltip({
  log,
  t,
  attemptRows,
  duration,
  ttft,
  ttfb,
}: TimingProps & {
  duration: string | null;
  ttft: string | null;
  ttfb: string | null;
}) {
  const tps = computeTps(log);
  const fakeStream = detectFakeStream(log);
  const row = (label: string, value: string) => (
    <div className="flex items-center justify-between gap-3">
      <span className="text-muted-foreground">{label}</span>
      <span className="font-mono">{value}</span>
    </div>
  );
  return (
    <div className="min-w-[150px] space-y-0.5 text-xs">
      {row(t("requestLogs.duration"), duration ?? "—")}
      {ttft != null && row(t("requestLogs.ttft"), ttft)}
      {ttfb != null && row(t("requestLogs.ttfb"), ttfb)}
      {row(t("requestLogs.tps"), tps ? `${tps.value.toFixed(2)} t/s` : "—")}
      {fakeStream != null && (
        <div className="border-t border-border/50 pt-1 mt-1 max-w-[260px] space-y-0.5 text-warning-foreground">
          <div className="font-medium">
            {t("requestLogs.fakeStreamDetected")}
          </div>
          <div className="text-muted-foreground">
            {t("requestLogs.fakeStreamHint", {
              tokens: fakeStream.tokens,
              tail: formatDuration(fakeStream.tailMs) ?? "0ms",
            })}
          </div>
          <div className="text-muted-foreground">
            {t("requestLogs.fakeStreamReason")}
          </div>
        </div>
      )}
      {attemptRows.length > 0 && (
        <div className="border-t border-border/50 pt-1 mt-1">
          <RetryAttemptList rows={attemptRows} t={t} />
        </div>
      )}
    </div>
  );
}

const infoBadge =
  "text-[10px] h-5 px-1 font-mono rounded-md border-info-border bg-info-soft text-info-foreground";
const warningBadge =
  "text-[10px] h-5 px-1 font-mono rounded-md border-warning-border bg-warning-soft text-warning-foreground";

export function TimingBadges({
  log,
  t,
  retryCount,
  attemptRows,
  onOpenChange,
}: TimingProps & {
  retryCount: number;
  onOpenChange: (open: boolean) => void;
}) {
  const duration = formatDuration(getDurationMs(log));
  const ttft = formatDuration(getTtftMs(log));
  const ttfb = formatDuration(getTtfbMs(log));
  const fakeStream = detectFakeStream(log);
  const streamBadgeClass =
    log.is_stream && fakeStream == null ? infoBadge : warningBadge;
  let streamBadgeKey = "requestLogs.nonStreamBadge";
  if (log.is_stream) {
    streamBadgeKey =
      fakeStream != null
        ? "requestLogs.fakeStreamBadge"
        : "requestLogs.streamBadge";
  }
  return (
    <CellTooltip
      onOpenChange={onOpenChange}
      triggerClassName="max-w-full gap-1 overflow-x-auto overflow-y-hidden align-middle [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
      trigger={
        <>
          {duration && (
            <Badge
              variant="secondary"
              className="text-[10px] h-5 px-1 font-mono rounded-md border-0 cursor-default bg-muted text-muted-foreground"
            >
              {duration}
            </Badge>
          )}
          {ttfb != null && (
            <Badge variant="secondary" className={infoBadge}>
              {ttfb}
            </Badge>
          )}
          {retryCount > 0 && (
            <Badge variant="secondary" className={warningBadge}>
              {t("requestLogs.retryHopCount", { count: retryCount })}
            </Badge>
          )}
          <Badge variant="secondary" className={streamBadgeClass}>
            {t(streamBadgeKey)}
          </Badge>
        </>
      }
    >
      <TimingTooltip
        log={log}
        t={t}
        attemptRows={attemptRows}
        duration={duration}
        ttft={ttft}
        ttfb={ttfb}
      />
    </CellTooltip>
  );
}
