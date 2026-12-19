import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Virtuoso } from "react-virtuoso";
import { Check, Layers, Search } from "lucide-react";
import { SelectorTrigger } from "./selector-trigger";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Skeleton } from "@/components/ui/skeleton";
import type { Group } from "@/lib/api";
import { cn } from "@/lib/utils";

interface GroupSelectorProps {
  value: string;
  onChange: (groupId: string) => void;
  groups: Group[];
  isLoading: boolean;
  disabled?: boolean;
}

type SelectorRow = { kind: "auto" } | { kind: "group"; group: Group };

const ROW_HEIGHT = 52;
const LIST_MAX_HEIGHT = 240;

function GroupSelectorRow({
  row,
  value,
  autoLabel,
  autoHelp,
  onSelect,
}: {
  row: SelectorRow;
  value: string;
  autoLabel: string;
  autoHelp: string;
  onSelect: (groupId: string) => void;
}) {
  const isAuto = row.kind === "auto";
  const active = isAuto ? value === "" : value === row.group.id;
  const title = isAuto ? autoLabel : row.group.name;
  const description = isAuto ? autoHelp : row.group.description;

  return (
    <div className="pb-1">
      <button
        type="button"
        title={description || undefined}
        onClick={() => onSelect(isAuto ? "" : row.group.id)}
        className={cn(
          "flex w-full items-center gap-2 rounded-md border px-2.5 py-1.5 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          active
            ? "border-primary bg-primary/5"
            : "border-transparent hover:border-border hover:bg-muted/60",
        )}
      >
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-center gap-1.5">
            <span className="truncate text-sm font-medium">{title}</span>
            {!isAuto ? (
              <span className="shrink-0 rounded bg-muted px-1.5 py-0.5 font-mono text-[11px] tabular-nums text-muted-foreground">
                {row.group.billing_ratio}×
              </span>
            ) : null}
          </div>
          {description ? (
            <p className="mt-0.5 truncate text-xs text-muted-foreground">{description}</p>
          ) : null}
        </div>
        <Check
          className={cn("size-4 shrink-0 text-primary", active ? "opacity-100" : "opacity-0")}
          aria-hidden="true"
        />
      </button>
    </div>
  );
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

  const rows = useMemo<SelectorRow[]>(() => {
    const needle = query.trim().toLowerCase();
    const matched = groups.filter(
      (group) =>
        !needle
        || group.name.toLowerCase().includes(needle)
        || group.description.toLowerCase().includes(needle),
    );
    const showAuto = !needle || t("playground.groupAuto").toLowerCase().includes(needle);
    return [
      ...(showAuto ? [{ kind: "auto" as const }] : []),
      ...matched.map((group) => ({ kind: "group" as const, group })),
    ];
  }, [groups, query, t]);

  if (isLoading) {
    return <Skeleton className="h-8 w-24 rounded-md" />;
  }

  const select = (groupId: string) => {
    onChange(groupId);
    setOpen(false);
    setQuery("");
  };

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
          className="max-w-[10rem]"
          icon={<Layers aria-hidden="true" />}
        >
          {selectedGroup?.name || t("playground.groupAuto")}
        </SelectorTrigger>
      </PopoverTrigger>
      <PopoverContent className="w-80 max-w-[calc(100vw-2rem)] p-0" align="start">
        <div className="flex items-center gap-2 border-b px-2.5 py-2">
          <Search className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
          <Input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t("playground.searchGroups")}
            aria-label={t("playground.searchGroups")}
            className="h-7 border-0 p-0 text-sm shadow-none focus-visible:ring-0"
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
              computeItemKey={(_, row) => (row.kind === "auto" ? "__auto__" : row.group.id)}
              itemContent={(_, row) => (
                <GroupSelectorRow
                  row={row}
                  value={value}
                  autoLabel={t("playground.groupAuto")}
                  autoHelp={t("playground.groupAutoHelp")}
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
