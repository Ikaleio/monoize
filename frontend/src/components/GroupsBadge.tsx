import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Virtuoso } from "react-virtuoso";
import { ArrowDownWideNarrow, Globe, Layers, Lock } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import type { ApiKeyGroupRoutingMode, Group, User } from "@/lib/api";
import { resolveUserPermittedGroups } from "@/lib/group-access";
import { useDashboardGroups } from "@/lib/swr";
import { cn } from "@/lib/utils";

interface GroupsBadgeProps {
  /** Ordered registry ids; unknown ids fall back to a truncated id label. */
  groupIds: string[];
  /** Routing strategy when displaying an API key's effective group list. */
  routingMode?: ApiKeyGroupRoutingMode;
  variant?: "outline" | "secondary";
  className?: string;
}

const VIRTUALIZE_POPOVER_THRESHOLD = 6;

function GroupDetailRow({
  group,
  groupId,
  rank,
  privateLabel,
}: {
  group: Group | undefined;
  groupId: string;
  rank: number | null;
  privateLabel: string;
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
          {group && !group.user_selectable ? (
            <Badge variant="outline" className="gap-1 px-1.5 py-0 text-[10px]">
              <Lock className="size-2.5" aria-hidden="true" />
              {privateLabel}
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

function GroupPopoverList({
  groupIds,
  groupById,
  showRank,
  privateLabel,
  emptyLabel,
}: {
  groupIds: string[];
  groupById: Map<string, Group>;
  showRank: boolean;
  privateLabel: string;
  emptyLabel: string;
}) {
  if (groupIds.length === 0) {
    return (
      <p className="py-4 text-center text-xs text-muted-foreground">
        {emptyLabel}
      </p>
    );
  }
  if (groupIds.length > VIRTUALIZE_POPOVER_THRESHOLD) {
    return (
      <Virtuoso
        style={{ height: 260 }}
        data={groupIds}
        computeItemKey={(idx, id) => `${id}-${idx}`}
        itemContent={(idx, id) => (
          <div className="pb-1.5">
            <GroupDetailRow
              group={groupById.get(id)}
              groupId={id}
              rank={showRank ? idx + 1 : null}
              privateLabel={privateLabel}
            />
          </div>
        )}
      />
    );
  }
  return (
    <div className="flex max-h-72 flex-col gap-1.5 overflow-y-auto">
      {groupIds.map((id, idx) => (
        <GroupDetailRow
          key={`${id}-${idx}`}
          group={groupById.get(id)}
          groupId={id}
          rank={showRank ? idx + 1 : null}
          privateLabel={privateLabel}
        />
      ))}
    </div>
  );
}

/**
 * Compact group summary badge for tables and headers. Clicking opens a popover
 * showing full routing order, billing multiplier, visibility, and descriptions.
 */
export function GroupsBadge({
  groupIds,
  routingMode = "custom",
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

  const isAuto = routingMode === "auto" || routingMode === "lowest_price";
  if (!isAuto && groupIds.length === 0) return null;

  const firstId = groupIds[0];
  const firstLabel = firstId
    ? (groupById.get(firstId)?.name ?? `${firstId.slice(0, 8)}…`)
    : t("groupsBadge.noGroups");
  const overflowCount = Math.max(0, groupIds.length - 1);
  const headerText =
    routingMode === "auto"
      ? t("groupsBadge.autoDefaultHeader", { count: groupIds.length })
      : routingMode === "lowest_price"
        ? t("groupsBadge.autoLowestCostHeader", { count: groupIds.length })
        : groupIds.length > 1
          ? t("groupsBadge.routingPriority", { count: groupIds.length })
          : t("groupsBadge.customGroup");

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          onClick={(event) => event.stopPropagation()}
          aria-label={headerText}
          className={cn(
            "inline-flex max-w-full items-center gap-1 rounded-md focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
            className,
          )}
        >
          {isAuto ? (
            <Badge
              variant="outline"
              className="max-w-[10.5rem] gap-1 overflow-hidden border-dashed bg-transparent text-xs font-normal text-muted-foreground hover:bg-muted/60"
            >
              {routingMode === "lowest_price" ? (
                <ArrowDownWideNarrow
                  className="size-3 shrink-0"
                  aria-hidden="true"
                />
              ) : (
                <Layers className="size-3 shrink-0" aria-hidden="true" />
              )}
              <span className="min-w-0 truncate">
                {t(
                  routingMode === "lowest_price"
                    ? "groupsBadge.autoLowestCost"
                    : "groupsBadge.autoDefault",
                )}
              </span>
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
      <PopoverContent
        align="start"
        className="w-80 max-w-[calc(100vw-2rem)] p-2.5"
      >
        <div className="mb-2 flex items-center justify-between gap-2 border-b pb-2 text-xs font-medium text-muted-foreground">
          <span className="truncate">{headerText}</span>
          {isAuto ? (
            <Badge
              variant="secondary"
              className="shrink-0 px-1.5 py-0 text-[10px]"
            >
              {t(
                routingMode === "lowest_price"
                  ? "groupsBadge.lowestCostTag"
                  : "groupsBadge.autoTag",
              )}
            </Badge>
          ) : null}
        </div>
        <GroupPopoverList
          groupIds={groupIds}
          groupById={groupById}
          showRank={groupIds.length > 1}
          privateLabel={t("groups.privateBadge")}
          emptyLabel={t("groupsBadge.noGroups")}
        />
      </PopoverContent>
    </Popover>
  );
}

function UserAccessTriggerContent({
  isAdmin,
  includePublic,
  privateCount,
  firstPrivateName,
}: {
  isAdmin: boolean;
  includePublic: boolean;
  privateCount: number;
  firstPrivateName: string | null;
}) {
  const { t } = useTranslation();
  if (isAdmin) {
    return (
      <Badge
        variant="outline"
        className="gap-1 border-dashed bg-transparent text-xs font-normal text-muted-foreground hover:bg-muted/60"
      >
        <Globe className="size-3 shrink-0" aria-hidden="true" />
        <span>{t("groupsBadge.allGroups")}</span>
      </Badge>
    );
  }
  if (includePublic) {
    return (
      <>
        <Badge
          variant="outline"
          className="gap-1 border-dashed bg-transparent text-xs font-normal text-muted-foreground hover:bg-muted/60"
        >
          <Globe className="size-3 shrink-0" aria-hidden="true" />
          <span>{t("groupsBadge.publicAccess")}</span>
        </Badge>
        {privateCount > 0 ? (
          <Badge
            variant="secondary"
            className="gap-1 px-1.5 text-xs tabular-nums"
          >
            <Lock className="size-2.5 shrink-0" aria-hidden="true" />
            <span>
              {privateCount === 1 && firstPrivateName
                ? firstPrivateName
                : `+${privateCount}`}
            </span>
          </Badge>
        ) : null}
      </>
    );
  }
  return (
    <>
      <Badge
        variant="secondary"
        className="max-w-[9rem] gap-1 overflow-hidden text-xs"
      >
        <Lock className="size-2.5 shrink-0" aria-hidden="true" />
        <span className="min-w-0 truncate">
          {firstPrivateName ?? t("groupsBadge.restrictedNone")}
        </span>
      </Badge>
      {privateCount > 1 ? (
        <Badge
          variant="outline"
          className="shrink-0 px-1.5 text-xs tabular-nums text-muted-foreground"
        >
          +{privateCount - 1}
        </Badge>
      ) : null}
    </>
  );
}

/** Compact summary of a user's group access policy (All / Public + N private / Private only). */
export function UserGroupAccessBadge({
  user,
  className,
}: {
  user: Pick<
    User,
    "role" | "include_public_groups" | "group_ids" | "active_plan_group_ids"
  >;
  className?: string;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const { data: groups = [] } = useDashboardGroups();
  const groupById = useMemo(
    () => new Map(groups.map((group) => [group.id, group])),
    [groups],
  );
  const permittedIds = useMemo(
    () => resolveUserPermittedGroups(user, groups).map((group) => group.id),
    [user, groups],
  );
  const isAdmin = user.role === "admin" || user.role === "super_admin";
  const privateAssigned = useMemo(
    () =>
      (user.group_ids ?? []).filter(
        (id) => !groupById.get(id)?.user_selectable,
      ),
    [user.group_ids, groupById],
  );
  const firstPrivateName = privateAssigned[0]
    ? (groupById.get(privateAssigned[0])?.name ??
      `${privateAssigned[0].slice(0, 8)}…`)
    : null;

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          onClick={(event) => event.stopPropagation()}
          aria-label={t("groupsBadge.userAccessHeader", {
            count: permittedIds.length,
          })}
          className={cn(
            "inline-flex max-w-full items-center gap-1 rounded-md focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
            className,
          )}
        >
          <UserAccessTriggerContent
            isAdmin={isAdmin}
            includePublic={user.include_public_groups}
            privateCount={privateAssigned.length}
            firstPrivateName={firstPrivateName}
          />
        </button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        className="w-80 max-w-[calc(100vw-2rem)] p-2.5"
      >
        <div className="mb-2 flex items-center justify-between gap-2 border-b pb-2 text-xs font-medium text-muted-foreground">
          <span className="truncate">
            {t("groupsBadge.userAccessHeader", { count: permittedIds.length })}
          </span>
          <Badge
            variant="secondary"
            className="shrink-0 px-1.5 py-0 text-[10px]"
          >
            {isAdmin
              ? t("groupsBadge.allGroups")
              : user.include_public_groups
                ? t("groupsBadge.publicAccess")
                : t("groupsBadge.restrictedTag")}
          </Badge>
        </div>
        <GroupPopoverList
          groupIds={permittedIds}
          groupById={groupById}
          showRank={permittedIds.length > 1}
          privateLabel={t("groups.privateBadge")}
          emptyLabel={t("groupsBadge.noGroups")}
        />
      </PopoverContent>
    </Popover>
  );
}
