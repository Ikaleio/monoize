import { useTranslation } from "react-i18next";
import {
  ArrowDown,
  ArrowUp,
  Globe,
  GripVertical,
  Lock,
  Pencil,
  Trash2,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DataListActions,
  DataListCell,
  DataListDetails,
} from "@/components/ui/data-list";
import { RowAction } from "@/components/ui/row-action";
import { Switch } from "@/components/ui/switch";
import type { Group } from "@/lib/api";
import { cn } from "@/lib/utils";

export interface GroupListRowProps {
  group: Group;
  authorizedCount: number;
  positionIndex: number;
  totalGroups: number;
  canDrag: boolean;
  isFiltered: boolean;
  reordering: boolean;
  dragging: boolean;
  onDragStart: (id: string) => void;
  onDragEnd: () => void;
  onDrop: (id: string) => void;
  onToggleUserSelectable: (group: Group, checked: boolean) => void;
  onMove: (from: number, to: number) => void;
  onEdit: (group: Group) => void;
  onDelete: (group: Group) => void;
}

function GroupRowActions({
  group,
  positionIndex,
  totalGroups,
  isFiltered,
  reordering,
  onMove,
  onEdit,
  onDelete,
}: {
  group: Group;
  positionIndex: number;
  totalGroups: number;
  isFiltered: boolean;
  reordering: boolean;
  onMove: (from: number, to: number) => void;
  onEdit: (group: Group) => void;
  onDelete: (group: Group) => void;
}) {
  const { t } = useTranslation();
  return (
    <DataListActions>
      {totalGroups > 1 && !isFiltered ? (
        <>
          <RowAction
            disabled={positionIndex === 0 || reordering}
            label={t("groups.moveUpItem", { name: group.name })}
            onClick={() => onMove(positionIndex, positionIndex - 1)}
          >
            <ArrowUp />
          </RowAction>
          <RowAction
            disabled={positionIndex === totalGroups - 1 || reordering}
            label={t("groups.moveDownItem", { name: group.name })}
            onClick={() => onMove(positionIndex, positionIndex + 1)}
          >
            <ArrowDown />
          </RowAction>
        </>
      ) : null}
      <RowAction
        label={t("common.editItem", { name: group.name })}
        onClick={() => onEdit(group)}
      >
        <Pencil />
      </RowAction>
      <RowAction
        destructive
        label={t("common.deleteItem", { name: group.name })}
        onClick={() => onDelete(group)}
      >
        <Trash2 />
      </RowAction>
    </DataListActions>
  );
}

function GroupPositionCell({
  group,
  positionIndex,
  canDrag,
  reordering,
  onDragStart,
  onDragEnd,
}: {
  group: Group;
  positionIndex: number;
  canDrag: boolean;
  reordering: boolean;
  onDragStart: (id: string) => void;
  onDragEnd: () => void;
}) {
  const { t } = useTranslation();
  return (
    <DataListCell label={t("groups.position")}>
      <span className="inline-flex items-center gap-1">
        {canDrag ? (
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-8 cursor-grab touch-manipulation active:cursor-grabbing"
            draggable={canDrag && !reordering}
            disabled={reordering}
            aria-label={t("groups.dragToReorderItem", { name: group.name })}
            title={t("groups.dragToReorder")}
            onDragStart={(event) => {
              event.dataTransfer.effectAllowed = "move";
              event.dataTransfer.setData("text/plain", group.id);
              onDragStart(group.id);
            }}
            onDragEnd={onDragEnd}
          >
            <GripVertical className="size-4 text-muted-foreground" />
          </Button>
        ) : null}
        <span className="min-w-6 font-mono text-xs tabular-nums text-muted-foreground">
          {positionIndex + 1}
        </span>
      </span>
    </DataListCell>
  );
}

/** Single row in the virtualized Groups list with Public/Private visibility. */
export function GroupListRow(props: GroupListRowProps) {
  const { t } = useTranslation();
  const { group, authorizedCount, positionIndex, canDrag, reordering } = props;
  return (
    <div
      className={cn(
        "contents",
        props.dragging && "[&>*]:bg-muted/50 [&>*]:opacity-60",
      )}
      onDragOver={(event) => {
        if (canDrag && !reordering) event.preventDefault();
      }}
      onDrop={(event) => {
        event.preventDefault();
        if (canDrag) props.onDrop(group.id);
      }}
    >
      <DataListDetails
        title={group.name}
        subtitle={
          group.description || `${t("groups.position")} ${positionIndex + 1}`
        }
        value={`${group.billing_ratio}×`}
      >
        <GroupPositionCell
          group={group}
          positionIndex={positionIndex}
          canDrag={canDrag}
          reordering={reordering}
          onDragStart={props.onDragStart}
          onDragEnd={props.onDragEnd}
        />
        <DataListCell
          primary
          className={
            !group.user_selectable && authorizedCount > 0
              ? undefined
              : "hidden md:block"
          }
        >
          <div className="flex min-w-0 items-center gap-2">
            <span
              className="hidden truncate font-medium md:inline"
              title={group.name}
            >
              {group.name}
            </span>
            {!group.user_selectable && authorizedCount > 0 ? (
              <Badge
                variant="outline"
                className="shrink-0 gap-1 px-1.5 py-0 text-[11px] font-normal text-muted-foreground"
              >
                <Lock className="size-2.5" aria-hidden="true" />
                {t("groups.authorizedUsersCount", { count: authorizedCount })}
              </Badge>
            ) : null}
          </div>
          {group.description ? (
            <p
              className="mt-0.5 hidden truncate text-xs text-muted-foreground md:block"
              title={group.description}
            >
              {group.description}
            </p>
          ) : null}
        </DataListCell>
        <DataListCell
          label={t("groups.billingRatio")}
          align="end"
          className="pr-4"
        >
          <span className="rounded bg-muted px-1.5 py-0.5 font-mono text-xs tabular-nums text-foreground">
            {group.billing_ratio}×
          </span>
        </DataListCell>
        <DataListCell label={t("groups.visibility")}>
          <div className="flex items-center gap-2">
            <Switch
              className="align-middle"
              checked={group.user_selectable}
              aria-label={t("groups.publicToggleItem", { name: group.name })}
              onCheckedChange={(checked) =>
                props.onToggleUserSelectable(group, checked)
              }
            />
            <span className="inline-flex items-center gap-1 text-xs text-muted-foreground">
              {group.user_selectable ? (
                <>
                  <Globe className="size-3" aria-hidden="true" />
                  {t("groups.publicBadge")}
                </>
              ) : (
                <>
                  <Lock className="size-3" aria-hidden="true" />
                  {t("groups.privateBadge")}
                </>
              )}
            </span>
          </div>
        </DataListCell>
        <GroupRowActions
          group={group}
          positionIndex={positionIndex}
          totalGroups={props.totalGroups}
          isFiltered={props.isFiltered}
          reordering={reordering}
          onMove={props.onMove}
          onEdit={props.onEdit}
          onDelete={props.onDelete}
        />
      </DataListDetails>
    </div>
  );
}
