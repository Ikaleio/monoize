import { useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Virtuoso } from "react-virtuoso";
import { Bot, Plus, SearchX, X } from "lucide-react";
import { ModelBadge } from "@/components/ModelBadge";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { EmptyState } from "@/components/ui/empty-state";
import { Input } from "@/components/ui/input";
import { QueryError } from "@/components/ui/query-error";
import { Skeleton } from "@/components/ui/skeleton";

interface ModelMultiSelectProps {
  /** Selected exact model IDs, in stored order. */
  value: string[];
  /** Model IDs that can currently be routed. */
  options: string[];
  /** Optional model_id -> provider map for brand icons in ModelBadge. */
  modelProviders?: ReadonlyMap<string, string | null>;
  loading?: boolean;
  error?: unknown;
  onRetry?: () => unknown;
  onChange: (value: string[]) => void;
  /** Allows adding a typed ID that is not in `options`. */
  allowCustom?: boolean;
  /** Accessible name of the option list. */
  label: string;
}

const MODEL_ROW_HEIGHT = 42;
const MODEL_LIST_MAX_HEIGHT = 256;

function SelectedModelBadges({
  selected,
  modelProviders,
  deleteLabel,
  onRemove,
}: {
  selected: string[];
  modelProviders?: ReadonlyMap<string, string | null>;
  deleteLabel: string;
  onRemove: (id: string) => void;
}) {
  if (selected.length === 0) return null;
  return (
    <div className="flex max-h-28 flex-wrap gap-1.5 overflow-y-auto scrollbar-gutter-stable rounded-md border bg-muted/30 p-2">
      {selected.map((id) => (
        <span
          key={id}
          className="inline-flex max-w-full items-center gap-0.5 rounded-md border bg-card pr-1"
        >
          <ModelBadge
            model={id}
            provider={modelProviders?.get(id)}
            showDetails={false}
            className="min-w-0 shrink border-0 bg-transparent hover:bg-transparent"
          />
          <button
            type="button"
            aria-label={`${deleteLabel} ${id}`}
            onClick={() => onRemove(id)}
            className="inline-flex size-5 max-md:size-9 shrink-0 items-center justify-center rounded text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          >
            <X className="size-3" aria-hidden="true" />
          </button>
        </span>
      ))}
    </div>
  );
}

function ModelChecklist({
  label,
  idPrefix,
  filtered,
  selectedSet,
  availableSet,
  modelProviders,
  customCandidate,
  onAddCustom,
  onToggle,
}: {
  label: string;
  idPrefix: string;
  filtered: string[];
  selectedSet: ReadonlySet<string>;
  availableSet: ReadonlySet<string>;
  modelProviders?: ReadonlyMap<string, string | null>;
  customCandidate: string | null;
  onAddCustom: () => void;
  onToggle: (id: string, checked: boolean) => void;
}) {
  const { t } = useTranslation();
  const listHeight = Math.min(
    filtered.length * MODEL_ROW_HEIGHT,
    MODEL_LIST_MAX_HEIGHT,
  );

  return (
    <div
      role="group"
      aria-label={label}
      className="overflow-hidden rounded-md border"
    >
      {customCandidate ? (
        <button
          type="button"
          onClick={onAddCustom}
          className="flex w-full items-center gap-3 border-b px-3 py-2 text-left text-sm hover:bg-muted/50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
        >
          <Plus
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden="true"
          />
          <span className="min-w-0 truncate">
            {t("modelSelect.addCustom", { model: customCandidate })}
          </span>
        </button>
      ) : null}
      {filtered.length > 0 ? (
        <Virtuoso
          style={{ height: listHeight }}
          fixedItemHeight={MODEL_ROW_HEIGHT}
          data={filtered}
          computeItemKey={(_, id) => id}
          itemContent={(index, id) => {
            const checkboxId = `${idPrefix}-${index}`;
            const isCustom = !availableSet.has(id);
            return (
              <div className="flex h-[42px] items-center gap-2.5 border-b px-3 last:border-b-0 hover:bg-muted/50">
                <Checkbox
                  id={checkboxId}
                  checked={selectedSet.has(id)}
                  onCheckedChange={(checked) => onToggle(id, checked === true)}
                />
                <label
                  htmlFor={checkboxId}
                  className="flex min-w-0 flex-1 cursor-pointer items-center gap-2 self-stretch"
                >
                  <ModelBadge
                    model={id}
                    provider={modelProviders?.get(id)}
                    showDetails={false}
                    className="min-w-0 shrink border-0 bg-transparent px-0 hover:bg-transparent"
                  />
                  {isCustom ? (
                    <Badge variant="outline" className="shrink-0 text-[10px]">
                      {t("modelSelect.custom")}
                    </Badge>
                  ) : null}
                </label>
              </div>
            );
          }}
        />
      ) : null}
    </div>
  );
}

function ModelSelectEmptyState({ hasRows }: { hasRows: boolean }) {
  const { t } = useTranslation();
  return hasRows ? (
    <EmptyState
      variant="inline"
      icon={<SearchX className="size-7" aria-hidden="true" />}
      title={t("modelSelect.noMatch")}
      description={t("modelSelect.noMatchDescription")}
    />
  ) : (
    <EmptyState
      variant="inline"
      icon={<Bot className="size-7" aria-hidden="true" />}
      title={t("modelSelect.empty")}
      description={t("modelSelect.emptyDescription")}
    />
  );
}

function ModelSelectSummaryBar({
  selectedCount,
  availableCount,
  onClear,
}: {
  selectedCount: number;
  availableCount: number;
  onClear: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="flex flex-wrap items-center justify-between gap-2">
      <span className="text-sm tabular-nums text-muted-foreground">
        {t("modelSelect.summary", {
          selected: selectedCount,
          available: availableCount,
        })}
      </span>
      {selectedCount > 0 ? (
        <Button type="button" variant="ghost" size="sm" onClick={onClear}>
          <X data-icon="inline-start" aria-hidden="true" />
          {t("modelSelect.clear")}
        </Button>
      ) : null}
    </div>
  );
}

/** Searchable virtualized checklist rendering ModelBadge rows (DS63). */
export function ModelMultiSelect({
  value,
  options,
  modelProviders,
  loading = false,
  error,
  onRetry,
  onChange,
  allowCustom = false,
  label,
}: ModelMultiSelectProps) {
  const { t } = useTranslation();
  const idPrefix = useId();
  const [query, setQuery] = useState("");

  const selected = useMemo(
    () => Array.from(new Set(value.map((id) => id.trim()).filter(Boolean))),
    [value],
  );
  const available = useMemo(
    () =>
      Array.from(
        new Set(options.map((id) => id.trim()).filter(Boolean)),
      ).sort(),
    [options],
  );
  const availableSet = useMemo(() => new Set(available), [available]);
  const selectedSet = useMemo(() => new Set(selected), [selected]);
  const rows = useMemo(
    () => [...selected, ...available.filter((id) => !selectedSet.has(id))],
    [available, selected, selectedSet],
  );

  const needle = query.trim();
  const loweredNeedle = needle.toLocaleLowerCase();
  const filtered = useMemo(
    () => rows.filter((id) => id.toLocaleLowerCase().includes(loweredNeedle)),
    [rows, loweredNeedle],
  );
  const customCandidate =
    allowCustom && needle !== "" && !rows.includes(needle) ? needle : null;
  const blockingError = error != null && available.length === 0;

  const toggle = (id: string, checked: boolean) =>
    onChange(
      checked
        ? [...selected, id]
        : selected.filter((selectedId) => selectedId !== id),
    );

  const addCustom = () => {
    if (!customCandidate) return;
    onChange([...selected, customCandidate]);
    setQuery("");
  };

  return (
    <div className="flex flex-col gap-3">
      <ModelSelectSummaryBar
        selectedCount={selected.length}
        availableCount={available.length}
        onClear={() => onChange([])}
      />

      <SelectedModelBadges
        selected={selected}
        modelProviders={modelProviders}
        deleteLabel={t("common.delete")}
        onRemove={(id) => toggle(id, false)}
      />

      <Input
        type="search"
        value={query}
        onChange={(event) => setQuery(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && customCandidate) {
            event.preventDefault();
            addCustom();
          }
        }}
        placeholder={t("modelSelect.search")}
        aria-label={t("modelSelect.search")}
        autoComplete="off"
      />

      {error != null && onRetry ? (
        <QueryError onRetry={onRetry} stale={!blockingError} />
      ) : null}

      {loading ? (
        <div
          className="flex flex-col gap-2"
          aria-busy="true"
          aria-label={t("common.loading")}
        >
          {Array.from({ length: 4 }, (_, index) => (
            <Skeleton key={index} className="h-9 w-full" />
          ))}
        </div>
      ) : blockingError && selected.length === 0 ? null : filtered.length > 0 ||
        customCandidate ? (
        <ModelChecklist
          label={label}
          idPrefix={idPrefix}
          filtered={filtered}
          selectedSet={selectedSet}
          availableSet={availableSet}
          modelProviders={modelProviders}
          customCandidate={customCandidate}
          onAddCustom={addCustom}
          onToggle={toggle}
        />
      ) : (
        <ModelSelectEmptyState hasRows={rows.length > 0} />
      )}
    </div>
  );
}
