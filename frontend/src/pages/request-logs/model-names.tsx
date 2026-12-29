import { ArrowRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { RequestLog } from "@/lib/request-log-types";
import { requestedModel } from "./utils";

/** The names a model had on its way: asked for, routed, sent and reported. */
export function ModelNames({
  log,
  showActual,
}: {
  log: RequestLog;
  /** The upstream reports another model than the one it was asked for. */
  showActual: boolean;
}) {
  const { t } = useTranslation();
  const names = [
    [t("requestLogs.requestedModel"), requestedModel(log)],
    [t("requestLogs.model"), log.model],
    [
      t("requestLogs.upstreamModel"),
      log.upstream_model !== log.model && log.upstream_model,
    ],
    [
      t("requestLogs.upstreamResponseModel"),
      showActual && log.upstream_response_model,
    ],
  ];
  return names.map(
    ([label, name]) =>
      name && (
        <div
          key={String(label)}
          className="flex items-center justify-between gap-3"
        >
          <span>{label}</span>
          <span className="font-mono">{name}</span>
        </div>
      ),
  );
}

/** Stands before the model of a row when a redirect replaced the name that was asked for. */
export function RequestedModel({ log }: { log: RequestLog }) {
  const { t } = useTranslation();
  const name = requestedModel(log);
  if (!name) return null;
  return (
    <span className="inline-flex min-w-0 items-center gap-1 text-muted-foreground">
      <span className="sr-only">{t("requestLogs.requestedModel")}</span>
      <span title={name} className="max-w-40 truncate font-mono text-[11px]">
        {name}
      </span>
      <ArrowRight className="size-3 shrink-0" aria-hidden="true" />
    </span>
  );
}

/** Follows the model of a row when the upstream reports another one. */
export function ReportedModel({ log }: { log: RequestLog }) {
  return (
    <span className="font-mono text-[10px] text-warning-foreground">
      ↳ {log.upstream_response_model}
    </span>
  );
}
