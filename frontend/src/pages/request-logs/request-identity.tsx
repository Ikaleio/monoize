import { useTranslation } from "react-i18next";
import type { RequestLog } from "@/lib/request-log-types";
import { cn } from "@/lib/utils";
import { keyName } from "../api-keys/key-form-state";
import { CellTooltip } from "./cell-tooltip";

/** The key of a request, and with `showUser` the user it belongs to. */
export function RequestIdentity({
  log,
  compact,
  showUser,
  onTooltipOpenChange,
}: {
  log: RequestLog;
  compact: boolean;
  showUser: boolean;
  onTooltipOpenChange: (open: boolean) => void;
}) {
  const { t } = useTranslation();
  const internalSourceDisplay =
    !log.api_key?.name && log.request_kind === "playground"
      ? t("requestLogs.playgroundSource")
      : !log.api_key?.name && log.request_kind === "active_probe_connectivity"
        ? t("requestLogs.modelProbe")
        : null;
  const tokenName =
    internalSourceDisplay || (log.api_key?.id && keyName(log.api_key, t));
  const tokenDisplay = tokenName || "-";
  if (compact && !tokenName && !showUser) return null;
  return (
    <td
      data-pair=""
      className="align-middle leading-4 md:min-w-24 md:whitespace-nowrap md:px-2 md:py-1"
    >
      {compact && (
        <span className="block font-sans text-xs text-muted-foreground">
          {[
            showUser && t("requestLogs.username"),
            tokenName && t("requestLogs.tokenName"),
          ]
            .filter(Boolean)
            .join(" / ")}
        </span>
      )}
      <span
        className={cn(
          "inline-flex items-start",
          compact
            ? "max-w-full flex-wrap items-center gap-x-1 whitespace-normal [overflow-wrap:anywhere]"
            : "max-w-24 flex-col",
        )}
      >
        {showUser && (
          <span className="max-w-full text-xs font-medium text-foreground md:h-4 md:truncate">
            {log.user?.username || "-"}
          </span>
        )}
        {compact ? (
          tokenName && (
            <span className="text-[13px]">
              {showUser && (
                <span aria-hidden className="text-muted-foreground">
                  /{" "}
                </span>
              )}
              {tokenName}
            </span>
          )
        ) : (
          <CellTooltip
            onOpenChange={onTooltipOpenChange}
            triggerClassName={cn(
              "h-4 max-w-full",
              showUser
                ? "text-[10px] text-muted-foreground"
                : "text-[11px] text-muted-foreground",
            )}
            trigger={<span className="min-w-0 truncate">{tokenDisplay}</span>}
          >
            <span className="text-xs">{tokenDisplay}</span>
          </CellTooltip>
        )}
      </span>
    </td>
  );
}
