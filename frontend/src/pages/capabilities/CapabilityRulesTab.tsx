import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
  FilePlus2,
  ListChecks,
  Pencil,
  Plus,
  RotateCcw,
  SearchX,
  SlidersHorizontal,
  Trash2,
} from "lucide-react";
import { useMediaQuery } from "@/hooks/use-media-query";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import { DataListActions, DataListCell, DataListDetails, DataListHead } from "@/components/ui/data-list";
import { VirtualDataList } from "@/components/ui/data-list-virtual";
import { DataTableShell, TableToolbarSearch } from "@/components/ui/data-table-shell";
import { EmptyState } from "@/components/ui/empty-state";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { QueryError } from "@/components/ui/query-error";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import type { CapabilityRuleOrigin, CapabilityRuleView } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { PROVIDER_PROTOCOLS } from "@/lib/capabilities";
import {
  deleteCapabilityRuleOptimistic,
  upsertCapabilityRuleOptimistic,
  useCapabilityRules,
} from "@/lib/swr";
import { CHAT_DIALECTS, PROVIDER_TYPE_CONFIG } from "@/pages/providers/shared";
import { MatcherSummary, OriginBadge } from "./rule-badges";
import { RuleEditorDialog } from "./RuleEditorDialog";
import { patchSummary, type RuleEditorTarget } from "./shared";

const ORIGINS: readonly CapabilityRuleOrigin[] = ["builtin", "builtin_override", "custom"];
// Radix Select reserves the empty string, so filter sentinels need their own values.
const ALL = "__all";
const UNSCOPED = "__unscoped";

function FilterSelect({
  label,
  value,
  onChange,
  options,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  options: Array<{ value: string; label: string }>;
}) {
  return (
    <Select value={value} onValueChange={onChange}>
      <SelectTrigger className="w-full md:w-44" aria-label={label}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectGroup>
          {options.map((option) => (
            <SelectItem key={option.value} value={option.value}>
              {option.label}
            </SelectItem>
          ))}
        </SelectGroup>
      </SelectContent>
    </Select>
  );
}

function RuleFilters({ count, children }: { count: number; children: ReactNode }) {
  const { t } = useTranslation();
  const compact = useMediaQuery("(max-width: 767px)");
  if (!compact) return children;
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button
          variant="outline"
          className="h-11 min-w-11 px-2"
          aria-label={`${t("common.filters")} (${count})`}
        >
          <SlidersHorizontal aria-hidden />
          {count > 0 ? count : <span className="sr-only">{t("common.filters")}</span>}
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="end"
        collisionPadding={12}
        className="grid max-h-[var(--radix-popover-content-available-height)] max-w-[calc(100vw-1.5rem)] gap-2 overflow-y-auto p-3"
      >
        {children}
      </PopoverContent>
    </Popover>
  );
}

/** Builtin and custom capability rules in application order. */
export function CapabilityRulesTab() {
  const { t } = useTranslation();
  const { data, error, isLoading, isValidating, mutate } = useCapabilityRules();
  const rules = useMemo(() => data ?? [], [data]);
  const [search, setSearch] = useState("");
  const [protocolFilter, setProtocolFilter] = useState(ALL);
  const [dialectFilter, setDialectFilter] = useState(ALL);
  const [familyFilter, setFamilyFilter] = useState(ALL);
  const [originFilter, setOriginFilter] = useState(ALL);
  const [editorTarget, setEditorTarget] = useState<RuleEditorTarget | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<CapabilityRuleView | null>(null);
  const [resetTarget, setResetTarget] = useState<CapabilityRuleView | null>(null);

  const families = useMemo(
    () => [...new Set(rules.flatMap((rule) => (rule.matcher.family ? [rule.matcher.family] : [])))].sort(),
    [rules],
  );
  const needle = search.trim().toLowerCase();
  const filtered = useMemo(
    () =>
      rules.filter(
        (rule) =>
          (protocolFilter === ALL ||
            (protocolFilter === UNSCOPED
              ? !rule.matcher.protocol
              : rule.matcher.protocol === protocolFilter)) &&
          (protocolFilter !== "chat_completion" ||
            dialectFilter === ALL ||
            (dialectFilter === UNSCOPED
              ? !rule.matcher.chat_dialect
              : rule.matcher.chat_dialect === dialectFilter)) &&
          (familyFilter === ALL || rule.matcher.family === familyFilter) &&
          (originFilter === ALL || rule.origin === originFilter) &&
          (!needle ||
            [
              rule.id,
              rule.description,
              rule.matcher.family,
              rule.matcher.exact_model,
              rule.matcher.glob_pattern,
            ].some((value) => value?.toLowerCase().includes(needle))),
      ),
    [rules, protocolFilter, dialectFilter, familyFilter, originFilter, needle],
  );

  const setEnabled = (rule: CapabilityRuleView, enabled: boolean) => {
    void upsertCapabilityRuleOptimistic(
      rule.id,
      {
        enabled,
        priority: rule.priority,
        matcher: rule.matcher,
        patch: rule.patch,
        description: rule.description,
      },
      rules,
      (saveError) => toastApiError(saveError, t, t("capabilities.rules.saveFailed")),
    ).catch(() => undefined);
  };

  const removeRule = async (rule: CapabilityRuleView) => {
    await deleteCapabilityRuleOptimistic(rule, rules, (deleteError) =>
      toastApiError(
        deleteError,
        t,
        t(rule.origin === "custom" ? "capabilities.rules.deleteFailed" : "capabilities.rules.resetFailed"),
      ),
    ).catch(() => undefined);
  };

  const openCreate = () => setEditorTarget({ mode: "create", template: null });

  if (isLoading) {
    return <TablePageSkeleton showHeader={false} />;
  }

  return (
    <>
      <RuleEditorDialog
        target={editorTarget}
        rules={rules}
        onOpenChange={(open) => {
          if (!open) setEditorTarget(null);
        }}
      />
      <ConfirmDeleteDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={t("capabilities.rules.deleteTitle")}
        description={t("capabilities.rules.deleteDescription", { id: deleteTarget?.id })}
        onConfirm={() => (deleteTarget ? removeRule(deleteTarget) : undefined)}
      />
      <AlertDialog
        open={resetTarget !== null}
        onOpenChange={(open) => {
          if (!open) setResetTarget(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("capabilities.rules.resetTitle")}</AlertDialogTitle>
            <AlertDialogDescription>
              {t("capabilities.rules.resetDescription", { id: resetTarget?.id })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                if (resetTarget) void removeRule(resetTarget);
              }}
            >
              {t("capabilities.rules.resetConfirm")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <div className="flex min-h-0 flex-1 flex-col gap-6">
        {error ? <QueryError onRetry={mutate} retrying={isValidating} stale={data !== undefined} /> : null}

        {data !== undefined ? (
          <DataTableShell
            fillHeight
            toolbar={
              <>
                <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2 md:w-full md:flex-none lg:w-auto">
                  <TableToolbarSearch
                    containerClassName="min-w-0 max-md:flex-1"
                    type="search"
                    value={search}
                    onChange={(event) => setSearch(event.target.value)}
                    placeholder={t("capabilities.rules.searchPlaceholder")}
                    aria-label={t("capabilities.rules.searchPlaceholder")}
                    autoComplete="off"
                  />
                  <RuleFilters
                    count={
                      [
                        protocolFilter,
                        familyFilter,
                        originFilter,
                        protocolFilter === "chat_completion" ? dialectFilter : ALL,
                      ].filter((value) => value !== ALL).length
                    }
                  >
                    <FilterSelect
                      label={t("capabilities.rules.filterProtocol")}
                      value={protocolFilter}
                      onChange={setProtocolFilter}
                      options={[
                        { value: ALL, label: t("capabilities.rules.allProtocols") },
                        { value: UNSCOPED, label: t("capabilities.rules.anyProtocol") },
                        ...PROVIDER_PROTOCOLS.map((protocol) => ({
                          value: protocol,
                          label: PROVIDER_TYPE_CONFIG[protocol].label,
                        })),
                      ]}
                    />
                    {protocolFilter === "chat_completion" ? (
                      <FilterSelect
                        label={t("capabilities.rules.filterDialect")}
                        value={dialectFilter}
                        onChange={setDialectFilter}
                        options={[
                          { value: ALL, label: t("capabilities.rules.allDialects") },
                          { value: UNSCOPED, label: t("capabilities.rules.anyDialect") },
                          ...CHAT_DIALECTS.map((dialect) => ({
                            value: dialect,
                            label: t(`providers.chatDialects.${dialect}`),
                          })),
                        ]}
                      />
                    ) : null}
                    <FilterSelect
                      label={t("capabilities.rules.filterFamily")}
                      value={familyFilter}
                      onChange={setFamilyFilter}
                      options={[
                        { value: ALL, label: t("capabilities.rules.allFamilies") },
                        ...families.map((family) => ({ value: family, label: family })),
                      ]}
                    />
                    <FilterSelect
                      label={t("capabilities.rules.filterOrigin")}
                      value={originFilter}
                      onChange={setOriginFilter}
                      options={[
                        { value: ALL, label: t("capabilities.rules.allOrigins") },
                        ...ORIGINS.map((origin) => ({
                          value: origin,
                          label: t(`capabilities.origin.${origin}`),
                        })),
                      ]}
                    />
                  </RuleFilters>
                </div>
                <Button onClick={openCreate} className="max-md:size-11">
                  <Plus data-icon="inline-start" aria-hidden="true" />
                  <span className="max-md:sr-only">{t("capabilities.rules.create")}</span>
                </Button>
              </>
            }
            isEmpty={rules.length === 0}
            emptyState={
              <EmptyState
                icon={<ListChecks className="size-10" aria-hidden="true" />}
                title={t("capabilities.rules.emptyTitle")}
              />
            }
          >
            {filtered.length === 0 ? (
              <EmptyState
                variant="inline"
                icon={<SearchX className="size-8" aria-hidden="true" />}
                title={t("common.noMatchesTitle")}
              />
            ) : (
              <VirtualDataList
                key={JSON.stringify([needle, protocolFilter, dialectFilter, familyFilter, originFilter])}
                columns="minmax(0,1.3fr) minmax(0,1.4fr) minmax(0,1.4fr) 4.5rem 7.5rem 3.5rem 7.5rem"
                label={t("capabilities.tabs.rules")}
                data={filtered}
                itemKey={(rule) => rule.id}
                header={
                  <>
                    <DataListHead>{t("capabilities.rules.rule")}</DataListHead>
                    <DataListHead>{t("capabilities.rules.matcher")}</DataListHead>
                    <DataListHead>{t("capabilities.rules.patch")}</DataListHead>
                    <DataListHead align="end">{t("capabilities.editor.priority")}</DataListHead>
                    <DataListHead>{t("capabilities.rules.origin")}</DataListHead>
                    <DataListHead>{t("common.enabled")}</DataListHead>
                    <DataListHead align="end">{t("common.actions")}</DataListHead>
                  </>
                }
              >
                {(rule) => {
                  const patch = patchSummary(rule.patch);
                  return (
                    <DataListDetails
                      title={rule.id}
                      subtitle={[
                        rule.matcher.exact_model ?? rule.matcher.glob_pattern ?? rule.matcher.family,
                        patch[0] ?? rule.description,
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                      value={rule.enabled ? <OriginBadge origin={rule.origin} /> : t("common.disabled")}
                    >
                      <DataListCell primary>
                        <div className="min-w-0">
                          {/* IDs share long prefixes (builtin:messages:claude-…), so wrap instead of truncating. */}
                          <p className="font-mono font-medium [overflow-wrap:anywhere]" title={rule.id}>
                            {rule.id.split(":").map((part, i) => (
                              <span key={i}>
                                {i > 0 && (
                                  <>
                                    :<wbr />
                                  </>
                                )}
                                {part}
                              </span>
                            ))}
                          </p>
                          {rule.description ? (
                            <p className="truncate text-muted-foreground" title={rule.description}>
                              {rule.description}
                            </p>
                          ) : null}
                        </div>
                      </DataListCell>
                      <DataListCell label={t("capabilities.rules.matcher")}>
                        {/* Compact rows end-align cell values; wide rows start-align them. */}
                        <MatcherSummary
                          matcher={rule.matcher}
                          className="justify-end [@container(min-width:56rem)]:justify-start"
                        />
                      </DataListCell>
                      <DataListCell label={t("capabilities.rules.patch")}>
                        {patch.length > 0 ? (
                          <Popover>
                            <PopoverTrigger asChild>
                              <button
                                className="grid w-full gap-1 text-left font-mono text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring"
                                type="button"
                              >
                                <span className="truncate underline decoration-dotted underline-offset-4">
                                  {patch[0]}
                                </span>
                                {patch.length > 1 && <span>+{patch.length - 1}</span>}
                              </button>
                            </PopoverTrigger>
                            <PopoverContent className="max-h-[min(60dvh,var(--radix-popover-content-available-height))] w-fit max-w-[min(90vw,32rem)] space-y-2 overflow-y-auto scrollbar-gutter-stable font-mono text-sm [overflow-wrap:anywhere]">
                              {patch.map((field) => (
                                <p key={field}>{field}</p>
                              ))}
                            </PopoverContent>
                          </Popover>
                        ) : (
                          <span className="text-muted-foreground">—</span>
                        )}
                      </DataListCell>
                      <DataListCell label={t("capabilities.editor.priority")} align="end">
                        <span className="tabular-nums">{rule.priority}</span>
                      </DataListCell>
                      <DataListCell label={t("capabilities.rules.origin")}>
                        <OriginBadge origin={rule.origin} />
                      </DataListCell>
                      <DataListCell label={t("common.enabled")}>
                        <Switch
                          checked={rule.enabled}
                          onCheckedChange={(enabled) => setEnabled(rule, enabled)}
                          aria-label={t("common.enableItem", { name: rule.id })}
                        />
                      </DataListCell>
                      <DataListActions>
                        <Button
                          variant="ghost"
                          size="icon"
                          className="size-11 touch-manipulation sm:size-9"
                          aria-label={t("common.editItem", { name: rule.id })}
                          onClick={() => setEditorTarget({ mode: "edit", rule })}
                        >
                          <Pencil />
                        </Button>
                        <Button
                          variant="ghost"
                          size="icon"
                          className="size-11 touch-manipulation sm:size-9"
                          title={t("capabilities.rules.duplicateItem", { name: rule.id })}
                          aria-label={t("capabilities.rules.duplicateItem", { name: rule.id })}
                          onClick={() => setEditorTarget({ mode: "create", template: rule })}
                        >
                          <FilePlus2 />
                        </Button>
                        {rule.origin === "builtin_override" ? (
                          <Button
                            variant="ghost"
                            size="icon"
                            className="size-11 touch-manipulation sm:size-9"
                            aria-label={t("capabilities.rules.resetItem", { name: rule.id })}
                            onClick={() => setResetTarget(rule)}
                          >
                            <RotateCcw />
                          </Button>
                        ) : rule.origin === "custom" ? (
                          <Button
                            variant="ghost"
                            size="icon"
                            className="size-11 touch-manipulation sm:size-9"
                            aria-label={t("common.deleteItem", { name: rule.id })}
                            onClick={() => setDeleteTarget(rule)}
                          >
                            <Trash2 className="text-error-foreground" />
                          </Button>
                        ) : null}
                      </DataListActions>
                    </DataListDetails>
                  );
                }}
              </VirtualDataList>
            )}
          </DataTableShell>
        ) : null}
      </div>
    </>
  );
}
