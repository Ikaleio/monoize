import { Badge } from "@/components/ui/badge";
import type { RequestLog } from "@/lib/request-log-types";
import { CellTooltip } from "./cell-tooltip";
import { RetryAttemptList } from "./retry-attempt-list";
import { UpstreamDispatchBadge } from "./upstream-dispatch-badge";
import type { RetryAttemptRow } from "./utils";

/** Admin-only Channel of a log row: routing details and the upstream dispatch. */
export function ChannelDetails({
  log,
  compact,
  attemptRows,
  affinityTargetDisplay,
  showUpstreamResponseModel,
  onOpenChange,
  onDispatchOpenChange,
  t,
}: {
  log: RequestLog;
  compact: boolean;
  attemptRows: RetryAttemptRow[];
  affinityTargetDisplay: string | null;
  showUpstreamResponseModel: boolean;
  onOpenChange: (open: boolean) => void;
  onDispatchOpenChange: (open: boolean) => void;
  t: (key: string, options?: Record<string, unknown>) => string;
}) {
  const channelDisplay = log.channel?.name?.trim() || log.channel?.id || null;
  const providerDisplay =
    log.provider?.name?.trim() || log.provider?.id || null;
  const affinityHit = log.affinity?.hit === true;
  return (
    <span className="inline-flex min-w-0 max-w-full items-center gap-1">
      <CellTooltip
        onOpenChange={onOpenChange}
        triggerClassName={
          compact
            ? "relative z-[1] min-w-0 max-w-full gap-1 text-left text-[13px] text-muted-foreground whitespace-normal [overflow-wrap:anywhere]"
            : "h-4 gap-1 text-[10px] text-muted-foreground"
        }
        trigger={
          <>
            <span
              className={
                compact ? "[text-box:trim-both_cap_alphabetic]" : undefined
              }
            >
              {compact && (
                <span className="sr-only">{t("requestLogs.channel")} </span>
              )}
              {channelDisplay ?? "-"}
            </span>
            {affinityHit ? (
              <Badge
                variant="secondary"
                className="h-4 shrink-0 rounded-md border-info-border bg-info-soft px-1 text-[10px] font-normal text-info-foreground"
              >
                {t("requestLogs.stickySession")}
              </Badge>
            ) : null}
          </>
        }
      >
        <div className="max-w-[480px] space-y-1 text-xs">
          {attemptRows.length > 0 && (
            <RetryAttemptList rows={attemptRows} t={t} />
          )}
          {providerDisplay && (
            <div>
              {t("requestLogs.modelProvider")}: {providerDisplay}
            </div>
          )}
          {channelDisplay && (
            <div className="flex items-center gap-1">
              <span>
                {t("requestLogs.channel")}: {channelDisplay}
              </span>
              {log.affinity?.hit === true && (
                <Badge
                  variant="secondary"
                  className="h-4 rounded-md px-1 text-[10px] font-normal"
                >
                  {t("requestLogs.affinityHit")}
                </Badge>
              )}
            </div>
          )}
          {affinityTargetDisplay && (
            <div>
              {t("requestLogs.affinityTarget")}: {affinityTargetDisplay}
            </div>
          )}
          {log.session_affinity_value && (
            <div>
              {t("requestLogs.sessionAffinity")}: {log.session_affinity_value}
            </div>
          )}
          {log.upstream_model && log.upstream_model !== log.model && (
            <div>
              {t("requestLogs.upstreamModel")}: {log.upstream_model}
            </div>
          )}
          {showUpstreamResponseModel ? (
            <div>
              {t("requestLogs.upstreamResponseModel")}:{" "}
              {log.upstream_response_model}
            </div>
          ) : null}
        </div>
      </CellTooltip>
      {log.upstream_dispatch && (
        <UpstreamDispatchBadge
          dispatch={log.upstream_dispatch}
          onOpenChange={onDispatchOpenChange}
        />
      )}
    </span>
  );
}
