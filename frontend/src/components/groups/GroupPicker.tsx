import { useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Virtuoso } from "react-virtuoso";
import {
  ArrowDown,
  ArrowUp,
  Check,
  ChevronsUpDown,
  GripVertical,
  Lock,
  Plus,
  Search,
  X,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { Skeleton } from "@/components/ui/skeleton";
import { useMediaQuery } from "@/hooks/use-media-query";
import type { Group } from "@/lib/api";
import { cn } from "@/lib/utils";

const COMPACT_ROW_HEIGHT = 54;
const LIST_MAX_HEIGHT = 244;
const VIRTUALIZE_SELECTED_THRESHOLD = 6;

function GroupCompactBody({
  group,
  fallbackId,
  singleLine,
}: {
  group: Group | undefined;
  fallbackId?: string;
  singleLine?: boolean;
}) {
  const { t } = useTranslation();
  return (
    <span className="min-w-0 flex-1 text-left">
      <span className="flex min-w-0 items-center gap-1.5">
        <span
          className="truncate text-sm font-medium text-foreground"
          title={group?.name}
        >
          {group ? group.name : t("groupPicker.unknownGroup")}
        </span>
        {group ? (
          <span className="inline-flex h-5 shrink-0 items-center rounded bg-muted px-1.5 font-mono text-[11px] leading-none tabular-nums text-muted-foreground">
            <span className="text-box-trim">{group.billing_ratio}×</span>
          </span>
        ) : fallbackId ? (
          <span className="truncate font-mono text-xs text-muted-foreground">
            {fallbackId}
          </span>
        ) : null}
        {group && !group.user_selectable ? (
          <span
            className="inline-flex h-5 shrink-0 items-center gap-1 rounded bg-muted px-1.5 text-[11px] leading-none text-muted-foreground"
            title={t("groups.privateBadge")}
          >
            <Lock className="size-3" aria-hidden="true" />
            <span className="text-box-trim sr-only sm:not-sr-only">
              {t("groups.privateBadge")}
            </span>
          </span>
        ) : null}
      </span>
      {!singleLine && group?.description ? (
        <span
          className="mt-0.5 block truncate text-xs text-muted-foreground"
          title={group.description}
        >
          {group.description}
        </span>
      ) : null}
    </span>
  );
}

function GroupOptionRow({
  group,
  selected,
  onSelect,
}: {
  group: Group;
  selected?: boolean;
  onSelect: (id: string) => void;
}) {
  return (
    <div style={{ height: COMPACT_ROW_HEIGHT }} className="py-0.5">
      <button
        type="button"
        aria-pressed={selected}
        title={group.description || undefined}
        onClick={() => onSelect(group.id)}
        className={cn(
          "flex size-full items-center gap-2.5 rounded-md px-2 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring",
          selected ? "bg-primary/10" : "hover:bg-muted/60",
        )}
      >
        <GroupCompactBody group={group} />
        {selected === undefined ? (
          <Plus
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden="true"
          />
        ) : selected ? (
          <Check className="size-4 shrink-0 text-primary" aria-hidden="true" />
        ) : null}
      </button>
    </div>
  );
}

interface GroupSingleSelectProps {
  id?: string;
  value: string;
  groups: Group[];
  loading: boolean;
  disabled?: boolean;
  onChange: (groupId: string) => void;
}

export function GroupSingleSelect({
  id,
  value,
  groups,
  loading,
  disabled,
  onChange,
}: GroupSingleSelectProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  if (loading) return <Skeleton className="h-9 w-full rounded-md" />;
  const selected = groups.find((group) => group.id === value);

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          id={id}
          type="button"
          variant="outline"
          disabled={disabled}
          className="h-9 w-full justify-between gap-2 px-3 font-normal"
        >
          {selected ? (
            <GroupCompactBody group={selected} singleLine />
          ) : (
            <span className="truncate text-muted-foreground">
              {t("groupPicker.selectPlaceholder")}
            </span>
          )}
          <ChevronsUpDown
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden="true"
          />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        className="flex w-[var(--radix-popover-trigger-width)] min-w-[min(280px,calc(100vw-2rem))] max-w-[calc(100vw-2rem)] flex-col overflow-hidden p-0"
      >
        <GroupCandidatePicker
          available={groups}
          selectedId={value}
          onSelect={(groupId) => {
            onChange(groupId);
            setOpen(false);
          }}
        />
      </PopoverContent>
    </Popover>
  );
}

interface GroupMultiSelectProps {
  value: string[];
  groups: Group[];
  loading: boolean;
  /** Enables drag-and-drop and up/down reordering; position 1 has highest routing priority. */
  sortable?: boolean;
  disabled?: boolean;
  /** Restricts which registry rows are offered as addable options. */
  optionFilter?: (group: Group) => boolean;
  onChange: (groupIds: string[]) => void;
}

interface SelectedGroupRowProps {
  group: Group | undefined;
  groupId: string;
  index: number;
  total: number;
  sortable: boolean;
  canDrag: boolean;
  disabled?: boolean;
  isDragging: boolean;
  isDropTarget: boolean;
  onDragStart: () => void;
  onDragOver: () => void;
  onDrop: () => void;
  onDragEnd: () => void;
  onMove: (delta: -1 | 1) => void;
  onRemove: () => void;
}

function SelectedGroupRow(props: SelectedGroupRowProps) {
  const { t } = useTranslation();
  const canMove = props.sortable && props.total > 1 && !props.disabled;
  return (
    <div
      draggable={props.canDrag}
      onDragStart={(event) => {
        if (!props.canDrag) return;
        event.dataTransfer.effectAllowed = "move";
        props.onDragStart();
      }}
      onDragOver={(event) => {
        if (!props.canDrag) return;
        event.preventDefault();
        props.onDragOver();
      }}
      onDrop={(event) => {
        if (!props.canDrag) return;
        event.preventDefault();
        props.onDrop();
      }}
      onDragEnd={props.onDragEnd}
      style={{ minHeight: COMPACT_ROW_HEIGHT }}
      className={cn(
        "flex flex-wrap items-center gap-x-2 rounded-md px-1.5 py-1.5 transition-colors select-none hover:bg-muted/60 sm:px-2",
        props.canDrag && "cursor-grab active:cursor-grabbing",
        props.isDragging && "opacity-50",
        props.isDropTarget && "bg-primary/10 ring-1 ring-inset ring-primary/50",
      )}
    >
      <div
        className={cn(
          "flex min-w-0 flex-1 items-center gap-1.5 sm:gap-2",
          canMove && "basis-48",
        )}
      >
        {props.canDrag && (
          <GripVertical
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden="true"
          />
        )}
        {props.sortable && (
          <span className="text-box-trim shrink-0 font-mono text-xs font-medium tabular-nums text-muted-foreground">
            {props.index + 1}
          </span>
        )}
        <GroupCompactBody group={props.group} fallbackId={props.groupId} />
      </div>
      <div className="ml-auto flex shrink-0 items-center text-muted-foreground sm:gap-0.5">
        {canMove ? (
          <>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="size-7"
              disabled={props.index === 0}
              aria-label={t("groups.moveUpItem", {
                name: props.group?.name ?? props.groupId,
              })}
              onClick={() => props.onMove(-1)}
            >
              <ArrowUp className="size-3.5" aria-hidden="true" />
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="size-7"
              disabled={props.index === props.total - 1}
              aria-label={t("groups.moveDownItem", {
                name: props.group?.name ?? props.groupId,
              })}
              onClick={() => props.onMove(1)}
            >
              <ArrowDown className="size-3.5" aria-hidden="true" />
            </Button>
          </>
        ) : null}
        <Button
          type="button"
          variant="ghost"
          size="icon"
          className="size-7"
          aria-label={t("common.deleteItem", {
            name: props.group?.name ?? props.groupId,
          })}
          disabled={props.disabled}
          onClick={props.onRemove}
        >
          <X className="size-3.5" aria-hidden="true" />
        </Button>
      </div>
    </div>
  );
}

function GroupCandidatePicker({
  available,
  selectedId,
  onSelect,
}: {
  available: Group[];
  selectedId?: string;
  onSelect: (groupId: string) => void;
}) {
  const { t } = useTranslation();
  const input = useRef<HTMLInputElement>(null);
  const narrow = useMediaQuery("(max-width: 639px)");
  const [query, setQuery] = useState("");
  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return available;
    return available.filter(
      (group) =>
        group.name.toLowerCase().includes(needle) ||
        group.description.toLowerCase().includes(needle),
    );
  }, [available, query]);
  const height = Math.min(
    filtered.length * COMPACT_ROW_HEIGHT,
    LIST_MAX_HEIGHT,
  );

  return (
    <>
      <div className="flex h-9 shrink-0 items-center gap-2.5 border-b border-border/80 bg-muted/25 px-3 transition-colors focus-within:border-ring/60 focus-within:bg-muted/40">
        <Search
          className="size-4 shrink-0 text-muted-foreground"
          aria-hidden="true"
        />
        <input
          ref={input}
          type="text"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
            event.preventDefault();
            if (filtered.length === 1) onSelect(filtered[0].id);
          }}
          placeholder={t(
            narrow
              ? "groupPicker.searchShort"
              : "groupPicker.searchPlaceholder",
          )}
          aria-label={t("groupPicker.searchPlaceholder")}
          className="h-full min-w-0 flex-1 truncate rounded-none border-0 bg-transparent p-0 text-sm outline-none placeholder:text-muted-foreground/[0.65]"
          autoComplete="off"
        />
        {query && (
          <button
            type="button"
            aria-label={t("groupPicker.clearSearch")}
            className="-mr-2 inline-flex size-7 shrink-0 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            onClick={() => {
              setQuery("");
              input.current?.focus();
            }}
          >
            <X className="size-3.5" aria-hidden="true" />
          </button>
        )}
      </div>
      {filtered.length === 0 ? (
        <p
          role="status"
          className="px-3 py-5 text-center text-sm text-muted-foreground"
        >
          {t(
            available.length
              ? "groupPicker.noMatches"
              : "groupPicker.noOptions",
          )}
        </p>
      ) : (
        <div className="flex min-h-0 flex-col p-1">
          <Virtuoso
            style={{ height }}
            fixedItemHeight={COMPACT_ROW_HEIGHT}
            data={filtered}
            computeItemKey={(_, group) => group.id}
            itemContent={(_, group) => (
              <GroupOptionRow
                group={group}
                selected={
                  selectedId === undefined ? undefined : selectedId === group.id
                }
                onSelect={onSelect}
              />
            )}
          />
        </div>
      )}
    </>
  );
}

/**
 * Multi-select group picker for API keys, providers, and billing plans.
 * Renders compact two-line rows with search across name/description, virtualized
 * scrolling for long lists, and drag-and-drop ordering when `sortable`.
 */
export function GroupMultiSelect({
  value,
  groups,
  loading,
  sortable = false,
  disabled,
  optionFilter,
  onChange,
}: GroupMultiSelectProps) {
  const { t } = useTranslation();
  const finePointer = useMediaQuery("(pointer: fine)");
  const index = useMemo(() => new Map(groups.map((g) => [g.id, g])), [groups]);
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const [dropIndex, setDropIndex] = useState<number | null>(null);

  const available = useMemo(() => {
    const selected = new Set(value);
    return groups.filter(
      (group) =>
        !selected.has(group.id) && (!optionFilter || optionFilter(group)),
    );
  }, [groups, value, optionFilter]);

  if (loading) {
    return (
      <div className="space-y-2">
        <Skeleton className="h-12 w-full rounded-md" />
        <Skeleton className="h-12 w-full rounded-md" />
      </div>
    );
  }

  const canDrag = sortable && !disabled && finePointer && value.length > 1;
  const moveIndex = (from: number, to: number) => {
    if (from === to || to < 0 || to >= value.length) return;
    const next = [...value];
    const [moved] = next.splice(from, 1);
    next.splice(to, 0, moved);
    onChange(next);
  };

  const renderSelectedRow = (id: string, position: number) => (
    <SelectedGroupRow
      key={id}
      group={index.get(id)}
      groupId={id}
      index={position}
      total={value.length}
      sortable={sortable}
      canDrag={canDrag}
      disabled={disabled}
      isDragging={dragIndex === position}
      isDropTarget={dropIndex === position && dragIndex !== position}
      onDragStart={() => setDragIndex(position)}
      onDragOver={() => setDropIndex(position)}
      onDrop={() => {
        if (dragIndex !== null) moveIndex(dragIndex, position);
        setDragIndex(null);
        setDropIndex(null);
      }}
      onDragEnd={() => {
        setDragIndex(null);
        setDropIndex(null);
      }}
      onMove={(delta) => moveIndex(position, position + delta)}
      onRemove={() => onChange(value.filter((entry) => entry !== id))}
    />
  );

  return (
    <div className="space-y-2.5">
      {value.length > 0 ? (
        <div className="rounded-lg bg-muted/30 p-1">
          {value.length > VIRTUALIZE_SELECTED_THRESHOLD ? (
            <Virtuoso
              style={{ height: 280 }}
              data={value}
              computeItemKey={(_, id) => id}
              itemContent={(position, id) => renderSelectedRow(id, position)}
            />
          ) : (
            value.map(renderSelectedRow)
          )}
        </div>
      ) : null}

      {sortable && value.length > 1 && !disabled ? (
        <p className="text-xs text-muted-foreground">
          {t("groupPicker.dragHint")}
        </p>
      ) : null}

      {available.length > 0 && !disabled ? (
        <div className="overflow-hidden rounded-lg border">
          <GroupCandidatePicker
            available={available}
            onSelect={(groupId) => onChange([...value, groupId])}
          />
        </div>
      ) : value.length === 0 ? (
        <p className="text-xs text-muted-foreground">
          {t("groupPicker.noOptions")}
        </p>
      ) : null}
    </div>
  );
}
