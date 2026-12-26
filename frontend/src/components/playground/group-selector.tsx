import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Virtuoso } from "react-virtuoso";
import { ArrowDownWideNarrow, Check, Layers, Lock, Search } from "lucide-react";
import { SelectorTrigger } from "./selector-trigger";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { Skeleton } from "@/components/ui/skeleton";
import type { Group } from "@/lib/api";
import { cn } from "@/lib/utils";

/** Sentinel value representing Auto (Lowest cost) in the Playground group selector. */
export const PLAYGROUND_GROUP_LOWEST_PRICE = "__lowest_price__";

interface GroupSelectorProps {
  value: string;
  onChange: (groupId: string) => void;
  groups: Group[];
  isLoading: boolean;
  disabled?: boolean;
}

type SelectorRow =
  { kind: "auto" } | { kind: "lowest_price" } | { kind: "group"; group: Group };

const ROW_HEIGHT = 52;
const LIST_MAX_HEIGHT = 260;

function GroupSelectorRow({
  row,
  value,
  autoLabel,
  autoHelp,
  lowestLabel,
  lowestHelp,
  privateLabel,
  onSelect,
}: {
  row: SelectorRow;
  value: string;
  autoLabel: string;
  autoHelp: string;
  lowestLabel: string;
  lowestHelp: string;
  privateLabel: string;
  onSelect: (groupId: string) => void;
}) {
  const targetValue =
    row.kind === "auto"
      ? ""
      : row.kind === "lowest_price"
        ? PLAYGROUND_GROUP_LOWEST_PRICE
        : row.group.id;
  const active = value === targetValue;
  const title =
    row.kind === "auto"
      ? autoLabel
      : row.kind === "lowest_price"
        ? lowestLabel
        : row.group.name;
  const description =
    row.kind === "auto"
      ? autoHelp
      : row.kind === "lowest_price"
        ? lowestHelp
        : row.group.description;

  return (
    <div className="pb-1">
      <button
        type="button"
        title={description || undefined}
        onClick={() => onSelect(targetValue)}
        className={cn(
          "flex w-full items-center gap-2 rounded-md border px-2.5 py-1.5 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          active
            ? "border-primary bg-primary/5"
            : "border-transparent hover:border-border hover:bg-muted/60",
        )}
      >
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-center gap-1.5">
            {row.kind === "auto" ? (
              <Layers
                className="size-3.5 shrink-0 text-muted-foreground"
                aria-hidden="true"
              />
            ) : row.kind === "lowest_price" ? (
              <ArrowDownWideNarrow
                className="size-3.5 shrink-0 text-muted-foreground"
                aria-hidden="true"
              />
            ) : null}
            <span className="truncate text-sm font-medium">{title}</span>
            {row.kind === "group" ? (
              <>
                <span className="shrink-0 rounded bg-muted px-1.5 py-0.5 font-mono text-[11px] tabular-nums text-muted-foreground">
                  {row.group.billing_ratio}×
                </span>
                {!row.group.user_selectable ? (
                  <Badge
                    variant="outline"
                    className="shrink-0 gap-1 px-1.5 py-0 text-[10px]"
                  >
                    <Lock className="size-2.5" aria-hidden="true" />
                    {privateLabel}
                  </Badge>
                ) : null}
              </>
            ) : null}
          </div>
          {description ? (
            <p className="mt-0.5 truncate text-xs text-muted-foreground">
              {description}
            </p>
          ) : null}
        </div>
        <Check
          className={cn(
            "size-4 shrink-0 text-primary",
            active ? "opacity-100" : "opacity-0",
          )}
          aria-hidden="true"
        />
      </button>
    </div>
  );
}

function buildSelectorRows(
  groups: Group[],
  query: string,
  autoLabel: string,
  lowestLabel: string,
): SelectorRow[] {
  const needle = query.trim().toLowerCase();
  const matched = groups.filter(
    (group) =>
      !needle ||
      group.name.toLowerCase().includes(needle) ||
      group.description.toLowerCase().includes(needle),
  );
  return [
    ...(!needle || autoLabel.toLowerCase().includes(needle)
      ? [{ kind: "auto" as const }]
      : []),
    ...(!needle || lowestLabel.toLowerCase().includes(needle)
      ? [{ kind: "lowest_price" as const }]
      : []),
    ...matched.map((group) => ({ kind: "group" as const, group })),
  ];
}

export function GroupSelector({
  value,
  onChange,
  groups,
  isLoading,
  disabled,
}: GroupSelectorProps) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");

  const selectedGroup = useMemo(
    () => groups.find((group) => group.id === value),
    [groups, value],
  );
  const rows = useMemo(
    () =>
      buildSelectorRows(
        groups,
        query,
        t("playground.groupAuto"),
        t("playground.groupLowestCost"),
      ),
    [groups, query, t],
  );

  if (isLoading) {
    return <Skeleton className="h-8 w-24 rounded-md" />;
  }

  const select = (groupId: string) => {
    onChange(groupId);
    setOpen(false);
    setQuery("");
  };
  const isLowest = value === PLAYGROUND_GROUP_LOWEST_PRICE;
  const triggerLabel = isLowest
    ? t("playground.groupLowestCost")
    : selectedGroup?.name || t("playground.groupAuto");
  const triggerIcon = isLowest ? (
    <ArrowDownWideNarrow aria-hidden="true" />
  ) : (
    <Layers aria-hidden="true" />
  );
  const listHeight = Math.min(rows.length * ROW_HEIGHT, LIST_MAX_HEIGHT);

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) setQuery("");
      }}
    >
      <PopoverTrigger asChild>
        <SelectorTrigger
          disabled={disabled}
          aria-label={t("playground.group")}
          className="max-w-[11rem]"
          icon={triggerIcon}
        >
          {triggerLabel}
        </SelectorTrigger>
      </PopoverTrigger>
      <PopoverContent
        className="w-80 max-w-[calc(100vw-2rem)] p-0"
        align="start"
      >
        <div className="flex items-center gap-2 border-b px-2.5 py-2">
          <Search
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden="true"
          />
          <Input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t("playground.searchGroups")}
            aria-label={t("playground.searchGroups")}
            className="h-7 border-0 bg-transparent p-0 text-sm shadow-none focus-visible:ring-0"
            autoComplete="off"
          />
        </div>
        {rows.length === 0 ? (
          <p className="px-3 py-6 text-center text-sm text-muted-foreground">
            {t("playground.noGroups")}
          </p>
        ) : (
          <div className="p-1.5">
            <Virtuoso
              style={{ height: listHeight }}
              fixedItemHeight={ROW_HEIGHT}
              data={rows}
              computeItemKey={(_, row) =>
                row.kind === "group" ? row.group.id : `__${row.kind}__`
              }
              itemContent={(_, row) => (
                <GroupSelectorRow
                  row={row}
                  value={value}
                  autoLabel={t("playground.groupAuto")}
                  autoHelp={t("playground.groupAutoHelp")}
                  lowestLabel={t("playground.groupLowestCost")}
                  lowestHelp={t("playground.groupLowestCostHelp")}
                  privateLabel={t("groups.privateBadge")}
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
