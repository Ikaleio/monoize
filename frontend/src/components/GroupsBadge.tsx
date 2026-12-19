import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Virtuoso } from "react-virtuoso";
import { CornerDownRight } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import type { Group } from "@/lib/api";
import { useDashboardGroups } from "@/lib/swr";
import { cn } from "@/lib/utils";

interface GroupsBadgeProps {
  /** Ordered registry ids; unknown ids fall back to a truncated id label. */
  groupIds: string[];
  /** Renders dashed inherited styling when the resource follows its owner's group. */
  inherited?: boolean;
  variant?: "outline" | "secondary";
  className?: string;
}

const VIRTUALIZE_POPOVER_THRESHOLD = 6;

function GroupDetailRow({
  group,
  groupId,
  rank,
  defaultLabel,
}: {
  group: Group | undefined;
  groupId: string;
  rank: number | null;
  defaultLabel: string;
}) {
  const label = group?.name ?? `${groupId.slice(0, 8)}…`;
  return (
    <div className="flex items-start gap-2.5 rounded-md border bg-background px-2.5 py-2">
      {rank !== null ? (
        <span className="mt-0.5 flex size-5 shrink-0 items-center justify-center rounded bg-secondary font-mono text-xs font-medium tabular-nums text-muted-foreground">
          {rank}
        </span>
      ) : null}
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="text-sm font-medium text-foreground">{label}</span>
          {group ? (
            <span className="rounded bg-muted px-1.5 py-0.5 font-mono text-[11px] tabular-nums text-muted-foreground">
              {group.billing_ratio}×
            </span>
          ) : null}
          {group?.is_default ? (
            <Badge variant="outline" className="px-1.5 py-0 text-[10px]">
              {defaultLabel}
            </Badge>
          ) : null}
        </div>
        {group?.description ? (
          <p className="mt-1 break-words text-xs leading-relaxed text-muted-foreground">
            {group.description}
          </p>
        ) : null}
      </div>
    </div>
  );
}

/**
 * Compact group summary badge for tables and headers. Clicking opens a popover
 * showing full routing order, billing multiplier, and group descriptions.
 */
export function GroupsBadge({
  groupIds,
  inherited = false,
  variant = "secondary",
  className,
}: GroupsBadgeProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const { data: groups = [] } = useDashboardGroups(groupIds.length > 0);
  const groupById = useMemo(
    () => new Map(groups.map((group) => [group.id, group])),
    [groups],
  );

  if (groupIds.length === 0) return null;

  const firstId = groupIds[0];
  const firstGroup = groupById.get(firstId);
  const firstLabel = firstGroup?.name ?? `${firstId.slice(0, 8)}…`;
  const overflowCount = groupIds.length - 1;
  const headerText = inherited
    ? t("groupsBadge.followingAccount")
    : groupIds.length > 1
      ? t("groupsBadge.routingPriority", { count: groupIds.length })
      : t("groupsBadge.customGroup");

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          onClick={(event) => event.stopPropagation()}
          aria-label={
            inherited
              ? `${t("groupsBadge.followingAccount")}: ${firstLabel}`
              : t("groupsBadge.groupsCount", { count: groupIds.length })
          }
          className={cn(
            "inline-flex max-w-full items-center gap-1 rounded-md focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
            className,
          )}
        >
          {inherited ? (
            <Badge
              variant="outline"
              className="max-w-[10rem] gap-1 overflow-hidden border-dashed bg-transparent text-xs font-normal text-muted-foreground hover:bg-muted/60"
            >
              <CornerDownRight className="size-3 shrink-0" aria-hidden="true" />
              <span className="min-w-0 truncate">{firstLabel}</span>
            </Badge>
          ) : (
            <>
              <Badge
                variant={variant}
                className="max-w-[10rem] shrink-0 overflow-hidden text-xs"
              >
                <span className="min-w-0 truncate">{firstLabel}</span>
              </Badge>
              {overflowCount > 0 ? (
                <Badge
                  variant="outline"
                  className="shrink-0 px-1.5 text-xs tabular-nums text-muted-foreground"
                >
                  +{overflowCount}
                </Badge>
              ) : null}
            </>
          )}
        </button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-80 max-w-[calc(100vw-2rem)] p-2.5">
        <div className="mb-2 flex items-center justify-between border-b pb-2 text-xs font-medium text-muted-foreground">
          <span>{headerText}</span>
          {inherited ? (
            <Badge variant="secondary" className="px-1.5 py-0 text-[10px]">
              {t("groupsBadge.inherited")}
            </Badge>
          ) : null}
        </div>
        {groupIds.length > VIRTUALIZE_POPOVER_THRESHOLD ? (
          <Virtuoso
            style={{ height: 260 }}
            data={groupIds}
            computeItemKey={(idx, id) => `${id}-${idx}`}
            itemContent={(idx, id) => (
              <div className="pb-1.5">
                <GroupDetailRow
                  group={groupById.get(id)}
                  groupId={id}
                  rank={!inherited && groupIds.length > 1 ? idx + 1 : null}
                  defaultLabel={t("groupPicker.defaultBadge")}
                />
              </div>
            )}
          />
        ) : (
          <div className="flex max-h-72 flex-col gap-1.5 overflow-y-auto">
            {groupIds.map((id, idx) => (
              <GroupDetailRow
                key={`${id}-${idx}`}
                group={groupById.get(id)}
                groupId={id}
                rank={!inherited && groupIds.length > 1 ? idx + 1 : null}
                defaultLabel={t("groupPicker.defaultBadge")}
              />
            ))}
          </div>
        )}
      </PopoverContent>
    </Popover>
  );
}
