import { useMemo, useState } from "react";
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
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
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

function matchesGroupQuery(group: Group, needle: string): boolean {
  if (!needle) return true;
  return (
    group.name.toLowerCase().includes(needle) ||
    group.description.toLowerCase().includes(needle)
  );
}

/** Compact two-line body: name + multiplier on line 1, single-line truncated description on line 2. */
function GroupCompactBody({
  group,
  fallbackId,
  privateLabel,
  unknownLabel,
}: {
  group: Group | undefined;
  fallbackId?: string;
  privateLabel: string;
  unknownLabel: string;
}) {
  return (
    <div className="min-w-0 flex-1">
      <div className="flex min-w-0 items-center gap-1.5">
        <span className="truncate text-sm font-medium text-foreground">
          {group ? group.name : unknownLabel}
        </span>
        {group ? (
          <span className="shrink-0 rounded bg-muted px-1.5 py-0.5 font-mono text-[11px] tabular-nums text-muted-foreground">
            {group.billing_ratio}×
          </span>
        ) : fallbackId ? (
          <span className="truncate font-mono text-xs text-muted-foreground">
            {fallbackId}
          </span>
        ) : null}
        {group && !group.user_selectable ? (
          <Badge
            variant="outline"
            className="shrink-0 gap-1 px-1.5 py-0 text-[10px]"
          >
            <Lock className="size-2.5" aria-hidden="true" />
            {privateLabel}
          </Badge>
        ) : null}
      </div>
      {group?.description ? (
        <p
          className="mt-0.5 truncate text-xs text-muted-foreground"
          title={group.description}
        >
          {group.description}
        </p>
      ) : null}
    </div>
  );
}

function GroupSingleOptionRow({
  group,
  selected,
  privateLabel,
  unknownLabel,
  onSelect,
}: {
  group: Group;
  selected: boolean;
  privateLabel: string;
  unknownLabel: string;
  onSelect: (id: string) => void;
}) {
  return (
    <div className="pb-1">
      <button
        type="button"
        title={group.description || undefined}
        onClick={() => onSelect(group.id)}
        className={cn(
          "flex w-full items-center gap-2 rounded-md border px-2.5 py-1.5 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          selected
            ? "border-primary bg-primary/5"
            : "border-transparent hover:border-border hover:bg-muted/60",
        )}
      >
        <GroupCompactBody
          group={group}
          privateLabel={privateLabel}
          unknownLabel={unknownLabel}
        />
        <Check
          className={cn(
            "size-4 shrink-0 text-primary",
            selected ? "opacity-100" : "opacity-0",
          )}
          aria-hidden="true"
        />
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

function GroupSingleTrigger({
  id,
  open,
  disabled,
  selected,
}: {
  id?: string;
  open: boolean;
  disabled?: boolean;
  selected: Group | undefined;
}) {
  const { t } = useTranslation();
  return (
    <Button
      id={id}
      type="button"
      variant="outline"
      role="combobox"
      aria-expanded={open}
      disabled={disabled}
      className="h-9 w-full justify-between gap-2 px-3 font-normal"
    >
      {selected ? (
        <span className="flex min-w-0 items-center gap-1.5">
          <span className="truncate font-medium">{selected.name}</span>
          <span className="shrink-0 rounded bg-muted px-1.5 py-0.5 font-mono text-[11px] tabular-nums text-muted-foreground">
            {selected.billing_ratio}×
          </span>
          {!selected.user_selectable ? (
            <Badge
              variant="outline"
              className="shrink-0 gap-1 px-1.5 py-0 text-[10px]"
            >
              <Lock className="size-2.5" aria-hidden="true" />
              {t("groups.privateBadge")}
            </Badge>
          ) : null}
        </span>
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
  );
}

/** Searchable, virtualized single-select group picker with compact two-line cards. */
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
  const [query, setQuery] = useState("");
  const index = useMemo(() => new Map(groups.map((g) => [g.id, g])), [groups]);
  const selected = value ? index.get(value) : undefined;
  const filtered = useMemo(
    () =>
      groups.filter((group) =>
        matchesGroupQuery(group, query.trim().toLowerCase()),
      ),
    [groups, query],
  );
  if (loading) return <Skeleton className="h-9 w-full rounded-md" />;
  const listHeight = Math.min(
    filtered.length * COMPACT_ROW_HEIGHT,
    LIST_MAX_HEIGHT,
  );
  const select = (groupId: string) => {
    onChange(groupId);
    setOpen(false);
    setQuery("");
  };

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) setQuery("");
      }}
    >
      <PopoverTrigger asChild>
        <GroupSingleTrigger
          id={id}
          open={open}
          disabled={disabled}
          selected={selected}
        />
      </PopoverTrigger>
      <PopoverContent
        align="start"
        className="w-[var(--radix-popover-trigger-width)] min-w-[280px] p-0"
      >
        <div className="flex items-center gap-2 border-b px-2.5 py-2">
          <Search
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden="true"
          />
          <Input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t("groupPicker.searchPlaceholder")}
            aria-label={t("groupPicker.searchPlaceholder")}
            className="h-7 border-0 p-0 text-sm shadow-none focus-visible:ring-0"
            autoComplete="off"
          />
        </div>
        {filtered.length === 0 ? (
          <p className="px-3 py-6 text-center text-sm text-muted-foreground">
            {t("groupPicker.noMatches")}
          </p>
        ) : (
          <div className="p-1.5">
            <Virtuoso
              style={{ height: listHeight }}
              fixedItemHeight={COMPACT_ROW_HEIGHT}
              data={filtered}
              computeItemKey={(_, group) => group.id}
              itemContent={(_, group) => (
                <GroupSingleOptionRow
                  group={group}
                  selected={group.id === value}
                  privateLabel={t("groups.privateBadge")}
                  unknownLabel={t("groupPicker.unknownGroup")}
                  onSelect={select}
                />
              )}
            />
          </div>
        )}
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
      className={cn(
        "flex items-center gap-2 rounded-md border bg-card px-2.5 py-1.5 transition-colors select-none",
        props.canDrag && "cursor-grab active:cursor-grabbing",
        props.isDragging && "opacity-50",
        props.isDropTarget && "border-primary bg-primary/5",
      )}
    >
      {props.sortable ? (
        <>
          <GripVertical
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden="true"
          />
          <span className="flex size-5 shrink-0 items-center justify-center rounded bg-secondary font-mono text-xs font-medium tabular-nums text-muted-foreground">
            {props.index + 1}
          </span>
        </>
      ) : null}
      <GroupCompactBody
        group={props.group}
        fallbackId={props.groupId}
        privateLabel={t("groups.privateBadge")}
        unknownLabel={t("groupPicker.unknownGroup")}
      />
      <div className="flex shrink-0 items-center gap-0.5">
        {props.sortable && props.total > 1 && !props.disabled ? (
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
          aria-label={t("common.delete")}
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
  query,
  onQueryChange,
  onAdd,
}: {
  available: Group[];
  query: string;
  onQueryChange: (query: string) => void;
  onAdd: (groupId: string) => void;
}) {
  const { t } = useTranslation();
  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return available.filter((group) => matchesGroupQuery(group, needle));
  }, [available, query]);
  const height = Math.min(
    Math.max(filtered.length, 1) * COMPACT_ROW_HEIGHT,
    LIST_MAX_HEIGHT,
  );

  return (
    <div className="overflow-hidden rounded-lg border bg-background">
      <div className="flex items-center gap-2 border-b bg-card px-2.5 py-2">
        <Search
          className="size-4 shrink-0 text-muted-foreground"
          aria-hidden="true"
        />
        <Input
          value={query}
          onChange={(event) => onQueryChange(event.target.value)}
          placeholder={t("groupPicker.searchPlaceholder")}
          aria-label={t("groupPicker.searchPlaceholder")}
          className="h-7 border-0 p-0 text-sm shadow-none focus-visible:ring-0"
          autoComplete="off"
        />
      </div>
      {filtered.length === 0 ? (
        <p className="px-3 py-5 text-center text-sm text-muted-foreground">
          {t("groupPicker.noMatches")}
        </p>
      ) : (
        <div className="p-1.5">
          <Virtuoso
            style={{ height }}
            fixedItemHeight={COMPACT_ROW_HEIGHT}
            data={filtered}
            computeItemKey={(_, group) => group.id}
            itemContent={(_, group) => (
              <div className="pb-1">
                <button
                  type="button"
                  title={group.description || undefined}
                  onClick={() => onAdd(group.id)}
                  className="flex w-full items-center gap-2 rounded-md border border-transparent bg-card px-2.5 py-1.5 text-left transition-colors hover:border-border hover:bg-muted/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                >
                  <Plus
                    className="size-3.5 shrink-0 text-muted-foreground"
                    aria-hidden="true"
                  />
                  <GroupCompactBody
                    group={group}
                    privateLabel={t("groups.privateBadge")}
                    unknownLabel={t("groupPicker.unknownGroup")}
                  />
                </button>
              </div>
            )}
          />
        </div>
      )}
    </div>
  );
}

/**
 * Multi-select group picker for API keys, providers, and billing plans.
 * Renders compact two-line cards with search across name/description, virtualized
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
  const [query, setQuery] = useState("");
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const [dropIndex, setDropIndex] = useState<number | null>(null);

  const available = useMemo(
    () =>
      groups.filter(
        (group) =>
          !value.includes(group.id) &&
          (optionFilter ? optionFilter(group) : true),
      ),
    [groups, value, optionFilter],
  );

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
        value.length > VIRTUALIZE_SELECTED_THRESHOLD ? (
          <Virtuoso
            style={{ height: Math.min(value.length * COMPACT_ROW_HEIGHT, 280) }}
            fixedItemHeight={COMPACT_ROW_HEIGHT}
            data={value}
            computeItemKey={(_, id) => id}
            itemContent={(position, id) => (
              <div className="pb-1.5">{renderSelectedRow(id, position)}</div>
            )}
          />
        ) : (
          <div className="flex flex-col gap-1.5">
            {value.map((id, position) => renderSelectedRow(id, position))}
          </div>
        )
      ) : null}

      {sortable && value.length > 1 && !disabled ? (
        <p className="text-xs text-muted-foreground">
          {t("groupPicker.dragHint")}
        </p>
      ) : null}

      {available.length > 0 && !disabled ? (
        <GroupCandidatePicker
          available={available}
          query={query}
          onQueryChange={setQuery}
          onAdd={(groupId) => onChange([...value, groupId])}
        />
      ) : value.length === 0 ? (
        <p className="text-xs text-muted-foreground">
          {t("groupPicker.noOptions")}
        </p>
      ) : null}
    </div>
  );
}
