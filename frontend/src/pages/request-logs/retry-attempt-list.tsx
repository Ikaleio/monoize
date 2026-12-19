import { formatDuration, type RetryAttemptRow } from "./utils";

/** The attempts of one request, in dispatch order. */
export function RetryAttemptList({
  rows,
  t,
}: {
  rows: RetryAttemptRow[];
  t: (key: string, options?: Record<string, unknown>) => string;
}) {
  return (
    <div className="space-y-1">
      <div className="font-medium">{t("requestLogs.retryChain")}</div>
      {rows.map((row, index) => (
        <div key={`${row.label}-${index}`} className="break-words">
          <span className="font-mono">{row.label}</span>
          {row.durationMs != null && (
            <span className="font-mono text-muted-foreground">
              {" "}
              {formatDuration(row.durationMs)}
            </span>
          )}
          {row.outcome === "served" ? (
            <span className="text-success">
              {" "}
              {t("requestLogs.retryHopServed")}
            </span>
          ) : (
            <>
              {row.upstreamStatus != null && (
                <span className="text-muted-foreground">
                  {" "}
                  {row.upstreamStatus}
                </span>
              )}
              {row.error && (
                <div className="text-muted-foreground whitespace-pre-wrap">
                  {row.error}
                </div>
              )}
            </>
          )}
        </div>
      ))}
    </div>
  );
}
