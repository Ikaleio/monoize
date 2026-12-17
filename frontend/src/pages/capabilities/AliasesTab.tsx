import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowRight, Info, Pencil, Plus, SearchX, Tags, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import { DataListActions, DataListCell, DataListDetails, DataListHead } from "@/components/ui/data-list";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { VirtualDataList } from "@/components/ui/data-list-virtual";
import { DataTableShell, TableToolbarSearch } from "@/components/ui/data-table-shell";
import { EmptyState } from "@/components/ui/empty-state";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { QueryError } from "@/components/ui/query-error";
import { StatusAlert } from "@/components/ui/status";
import { Switch } from "@/components/ui/switch";
import type { ModelAliasView } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { formatDateTime } from "@/lib/format-time";
import {
  deleteCapabilityAliasOptimistic,
  upsertCapabilityAliasOptimistic,
  useCapabilityAliases,
} from "@/lib/swr";
import { AliasEditorDialog } from "./AliasEditorDialog";
import type { AliasEditorTarget } from "./shared";

/** Admin model aliases, applied before capability rules match. */
export function AliasesTab() {
  const { t } = useTranslation();
  const { data, error, isLoading, isValidating, mutate } = useCapabilityAliases();
  const aliases = useMemo(() => data ?? [], [data]);
  const [search, setSearch] = useState("");
  const [editorTarget, setEditorTarget] = useState<AliasEditorTarget | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ModelAliasView | null>(null);

  const needle = search.trim().toLowerCase();
  const filtered = useMemo(
    () =>
      !needle
        ? aliases
        : aliases.filter((alias) =>
            [alias.id, alias.pattern, alias.target_model, alias.description].some((value) =>
              value?.toLowerCase().includes(needle),
            ),
          ),
    [aliases, needle],
  );

  const setEnabled = (alias: ModelAliasView, enabled: boolean) => {
    void upsertCapabilityAliasOptimistic(
      alias.id,
      {
        enabled,
        priority: alias.priority,
        pattern: alias.pattern,
        target_model: alias.target_model,
        description: alias.description,
      },
      aliases,
      (saveError) => toastApiError(saveError, t, t("capabilities.aliases.saveFailed")),
    ).catch(() => undefined);
  };

  const confirmDelete = async () => {
    if (!deleteTarget) return;
    await deleteCapabilityAliasOptimistic(deleteTarget.id, aliases, (deleteError) =>
      toastApiError(deleteError, t, t("capabilities.aliases.deleteFailed")),
    ).catch(() => undefined);
  };

  const openCreate = () => setEditorTarget({ mode: "create" });

  if (isLoading) {
    return <TablePageSkeleton showHeader={false} />;
  }

  const createButton = (
    <Button onClick={openCreate} className="max-md:size-11">
      <Plus data-icon="inline-start" aria-hidden="true" />
      <span className="max-md:sr-only">{t("capabilities.aliases.create")}</span>
    </Button>
  );

  return (
    <>
      <AliasEditorDialog
        target={editorTarget}
        aliases={aliases}
        onOpenChange={(open) => {
          if (!open) setEditorTarget(null);
        }}
      />
      <ConfirmDeleteDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={t("capabilities.aliases.deleteTitle")}
        description={t("capabilities.aliases.deleteDescription", {
          pattern: deleteTarget?.pattern,
          target: deleteTarget?.target_model,
        })}
        onConfirm={confirmDelete}
      />

      <div className="flex min-h-0 flex-1 flex-col gap-6">
        <div className="max-md:hidden">
          <StatusAlert
            variant="info"
            icon={<Info className="size-4" aria-hidden="true" />}
            title={t("capabilities.aliases.builtinTitle")}
            description={t("capabilities.aliases.builtinDescription")}
          />
        </div>

        {error ? <QueryError onRetry={mutate} retrying={isValidating} stale={data !== undefined} /> : null}

        {data !== undefined ? (
          <DataTableShell
            fillHeight
            toolbar={
              <>
                {aliases.length > 0 && (
                  <TableToolbarSearch
                    containerClassName="min-w-0 max-md:flex-1"
                    type="search"
                    value={search}
                    onChange={(event) => setSearch(event.target.value)}
                    placeholder={t("capabilities.aliases.searchPlaceholder")}
                    aria-label={t("capabilities.aliases.searchPlaceholder")}
                    autoComplete="off"
                  />
                )}
                <Popover>
                  <PopoverTrigger asChild>
                    <Button
                      variant="ghost"
                      size="icon"
                      className="md:hidden"
                      aria-label={t("capabilities.aliases.builtinTitle")}
                    >
                      <Info />
                    </Button>
                  </PopoverTrigger>
                  <PopoverContent collisionPadding={12} className="max-w-[calc(100vw-1.5rem)] text-sm">
                    {t("capabilities.aliases.builtinDescription")}
                  </PopoverContent>
                </Popover>
                {aliases.length > 0 && createButton}
              </>
            }
            isEmpty={aliases.length === 0}
            emptyState={
              <EmptyState
                icon={<Tags className="size-10" aria-hidden="true" />}
                title={t("capabilities.aliases.emptyTitle")}
                description={t("capabilities.aliases.emptyDescription")}
                action={createButton}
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
                key={needle}
                columns="minmax(0,1.6fr) 4.5rem 3.5rem 10rem 5rem"
                label={t("capabilities.tabs.aliases")}
                data={filtered}
                itemKey={(alias) => alias.id}
                header={
                  <>
                    <DataListHead>{t("capabilities.aliases.mapping")}</DataListHead>
                    <DataListHead align="end">{t("capabilities.editor.priority")}</DataListHead>
                    <DataListHead>{t("common.enabled")}</DataListHead>
                    <DataListHead>{t("capabilities.aliases.updated")}</DataListHead>
                    <DataListHead align="end">{t("common.actions")}</DataListHead>
                  </>
                }
              >
                {(alias) => (
                  <DataListDetails
                    title={alias.pattern}
                    subtitle={<>→ {alias.target_model}</>}
                    value={alias.enabled ? null : t("common.disabled")}
                  >
                    <DataListCell primary>
                      <div className="min-w-0">
                        <p className="flex min-w-0 flex-wrap items-center gap-x-2 font-mono font-medium">
                          <span className="break-all">{alias.pattern}</span>
                          <ArrowRight className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                          <span className="sr-only">{t("capabilities.aliases.mapsTo")}</span>
                          <span className="break-all">{alias.target_model}</span>
                        </p>
                        <p className="truncate text-muted-foreground" title={alias.description || alias.id}>
                          <span className="font-mono">{alias.id}</span>
                          {alias.description ? ` · ${alias.description}` : null}
                        </p>
                      </div>
                    </DataListCell>
                    <DataListCell label={t("capabilities.editor.priority")} align="end">
                      <span className="tabular-nums">{alias.priority}</span>
                    </DataListCell>
                    <DataListCell label={t("common.enabled")}>
                      <Switch
                        checked={alias.enabled}
                        onCheckedChange={(enabled) => setEnabled(alias, enabled)}
                        aria-label={t("common.enableItem", { name: alias.pattern })}
                      />
                    </DataListCell>
                    <DataListCell label={t("capabilities.aliases.updated")}>
                      <span className="tabular-nums text-muted-foreground">
                        {formatDateTime(alias.updated_at)}
                      </span>
                    </DataListCell>
                    <DataListActions>
                      <Button
                        variant="ghost"
                        size="icon"
                        className="size-11 touch-manipulation sm:size-9"
                        aria-label={t("common.editItem", { name: alias.pattern })}
                        onClick={() => setEditorTarget({ mode: "edit", alias })}
                      >
                        <Pencil />
                      </Button>
                      <Button
                        variant="ghost"
                        size="icon"
                        className="size-11 touch-manipulation sm:size-9"
                        aria-label={t("common.deleteItem", { name: alias.pattern })}
                        onClick={() => setDeleteTarget(alias)}
                      >
                        <Trash2 className="text-error-foreground" />
                      </Button>
                    </DataListActions>
                  </DataListDetails>
                )}
              </VirtualDataList>
            )}
          </DataTableShell>
        ) : null}
      </div>
    </>
  );
}
