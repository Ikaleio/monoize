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
