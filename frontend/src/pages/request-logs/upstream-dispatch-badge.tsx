import { Layers, ListEnd, RotateCcw } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { UpstreamDispatch } from "@/lib/request-log-types";
import { cn } from "@/lib/utils";
import { CellTooltip } from "./cell-tooltip";

const INPUT_STYLES = {
  full: {
    icon: Layers,
    className: "border-border bg-muted text-muted-foreground",
  },
  delta: {
    icon: ListEnd,
    className: "border-info-border bg-info-soft text-info-foreground",
  },
  replayed: {
    icon: RotateCcw,
    className: "border-warning-border bg-warning-soft text-warning-foreground",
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
  const { icon: Icon, className } = INPUT_STYLES[dispatch.input];
  const transport = t(`requestLogs.dispatch.transport.${dispatch.transport}`);
  const input = t(`requestLogs.dispatch.input.${dispatch.input}`, {
    items: dispatch.reused_items,
  });
  return (
    <CellTooltip
      onOpenChange={onOpenChange}
      trigger={
        <span
          className={cn(
            "inline-flex size-4 shrink-0 items-center justify-center rounded-sm border",
            className,
          )}
        >
          <Icon className="size-3" aria-hidden="true" />
          <span className="sr-only">{t("requestLogs.dispatch.title")}</span>
        </span>
      }
    >
      <div className="max-w-[320px] space-y-0.5 text-xs">
        <div className="font-medium">{t("requestLogs.dispatch.title")}</div>
        <div>{transport}</div>
        <div>{input}</div>
      </div>
    </CellTooltip>
  );
}
