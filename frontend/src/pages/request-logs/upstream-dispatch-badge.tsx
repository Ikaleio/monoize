import { Layers, ListEnd, RotateCcw } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { UpstreamDispatch } from "@/lib/request-log-types";
import { cn } from "@/lib/utils";
import { CellTooltip } from "./cell-tooltip";

const INPUT_STYLES = {
  full: {
    icon: Layers,
    iconClassName: undefined,
    badgeClassName: "border-border bg-muted text-muted-foreground",
    valueClassName: "text-foreground",
  },
  delta: {
    icon: ListEnd,
    // Lucide's ListEnd ink sits slightly low and right-heavy (tail + arrow at bottom-right).
    iconClassName: "-translate-x-[3%] -translate-y-[3%]",
    badgeClassName: "border-info-border bg-info-soft text-info-foreground",
    valueClassName: "text-info-foreground",
  },
  replayed: {
    icon: RotateCcw,
    // Lucide's RotateCcw arrowhead at top-left shifts optical weight slightly top-left.
    iconClassName: "translate-x-[2%] translate-y-[2%]",
    badgeClassName:
      "border-warning-border bg-warning-soft text-warning-foreground",
    valueClassName: "text-warning-foreground",
  },
} as const;

/** Admin-only square that shows how the serving attempt sent its input upstream. */
export function UpstreamDispatchBadge({
  dispatch,
  onOpenChange,
}: {
  dispatch: UpstreamDispatch;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useTranslation();
  const {
    icon: Icon,
    iconClassName,
    badgeClassName,
    valueClassName,
  } = INPUT_STYLES[dispatch.input];
  const transport = t(`requestLogs.dispatch.transport.${dispatch.transport}`);
  const inputLabel = t(`requestLogs.dispatch.input.${dispatch.input}`);
  return (
    <CellTooltip
      onOpenChange={onOpenChange}
      trigger={
        <span
          className={cn(
            "inline-flex size-4 shrink-0 items-center justify-center rounded-sm border",
            badgeClassName,
          )}
        >
          <Icon className={cn("size-3", iconClassName)} aria-hidden="true" />
          <span className="sr-only">
            {`${t("requestLogs.dispatch.title")}: ${transport}, ${inputLabel}`}
          </span>
        </span>
      }
    >
      <div className="min-w-[180px] max-w-[300px] space-y-1.5 py-0.5 text-xs">
        <div className="font-medium leading-none">
          {t("requestLogs.dispatch.title")}
        </div>
        <div className="space-y-1">
          <div className="flex items-baseline justify-between gap-4">
            <span className="text-muted-foreground">
              {t("requestLogs.dispatch.transportLabel")}
            </span>
            <span className="font-medium tabular-nums">{transport}</span>
          </div>
          <div className="flex items-baseline justify-between gap-4">
            <span className="text-muted-foreground">
              {t("requestLogs.dispatch.inputLabel")}
            </span>
            <span className={cn("font-medium", valueClassName)}>
              {inputLabel}
            </span>
          </div>
          {dispatch.input === "delta" && (
            <div className="flex items-baseline justify-between gap-4">
              <span className="text-muted-foreground">
                {t("requestLogs.dispatch.reusedLabel")}
              </span>
              <span className="font-medium tabular-nums">
                {t("requestLogs.dispatch.itemsCount", {
                  count: dispatch.reused_items,
                })}
              </span>
            </div>
          )}
        </div>
        {dispatch.input === "replayed" && (
          <div className="border-t border-border/50 pt-1.5 text-[11px] leading-snug text-muted-foreground">
            {t("requestLogs.dispatch.replayedNote", {
              count: dispatch.reused_items,
            })}
          </div>
        )}
      </div>
    </CellTooltip>
  );
}
