import { useTranslation } from "react-i18next";
import { ChevronsDownUp, ChevronsUpDown, CircleHelp } from "lucide-react";
import * as features from "@/features";
import { Button } from "@/components/ui/button";
import { TableToolbarSearch } from "@/components/ui/data-table-shell";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { SegmentedControl } from "@/components/ui/segmented-control";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { Group } from "@/lib/api";
import { cn } from "@/lib/utils";
import { PROVIDER_COLUMNS } from "./columns";

export type ProvidersStatusFilter = "all" | "enabled" | "attention";
export const ALL_GROUPS_VALUE = "__all__";

const STATUS_FILTER_OPTIONS: readonly ProvidersStatusFilter[] = [
  "all",
  "enabled",
  "attention",
];
const STATUS_FILTER_KEYS: Record<ProvidersStatusFilter, string> = {
  all: "providers.filterAll",
  enabled: "providers.filterEnabled",
  attention: "providers.filterAttention",
};

function ProvidersSearchHelpPopover() {
  const { t } = useTranslation();
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          className="size-9 shrink-0"
          aria-label={t("requestLogs.searchHelp")}
        >
          <CircleHelp className="size-4" />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="end"
        collisionPadding={12}
        className="w-96 max-w-[calc(100vw-1.5rem)] space-y-2 text-sm"
      >
        <p>{t("providers.searchHelp")}</p>
        <code className="block rounded-md bg-muted p-2 text-xs">
          provider:&quot;US West&quot; channel:primary model:gpt type:responses
        </code>
        <p className="font-mono text-xs">
          provider_id: · channel_id: ·{features.groups && " group: ·"} host:
        </p>
        <p className="font-mono text-xs">
          is:enabled / disabled / active{features.prices && " / unpriced"}
        </p>
        <p className="font-mono text-xs">
          status:healthy / unhealthy / disabled / no_traffic
        </p>
      </PopoverContent>
    </Popover>
  );
}

/** Fixed-width expand/collapse button preventing horizontal shift across locales. */
function ExpandAllToggleButton({
  anyExpanded,
  onToggle,
}: {
  anyExpanded: boolean;
  onToggle: () => void;
}) {
  const { t } = useTranslation();
  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      className="h-9 gap-1.5 text-xs"
      onClick={onToggle}
    >
      {anyExpanded ? (
        <ChevronsDownUp className="size-3.5 shrink-0" aria-hidden="true" />
      ) : (
        <ChevronsUpDown className="size-3.5 shrink-0" aria-hidden="true" />
      )}
      <span className="hidden sm:inline-grid">
        <span
          className={
            anyExpanded
              ? "invisible col-start-1 row-start-1"
              : "col-start-1 row-start-1"
          }
          aria-hidden={anyExpanded || undefined}
        >
          {t("providers.expandAll")}
        </span>
        <span
          className={
            anyExpanded
              ? "col-start-1 row-start-1"
              : "invisible col-start-1 row-start-1"
          }
          aria-hidden={!anyExpanded || undefined}
        >
          {t("providers.collapseAll")}
        </span>
      </span>
    </Button>
  );
}

/** Search bar, group/status filters, and expand/collapse toggle for the Providers table. */
export function ProvidersToolbar({
  search,
  onSearchChange,
  groupFilter,
  onGroupFilterChange,
  statusFilter,
  onStatusFilterChange,
  groups,
  visibleCount,
  totalCount,
  anyExpanded,
  onToggleExpandAll,
}: {
  search: string;
  onSearchChange: (value: string) => void;
  groupFilter: string;
  onGroupFilterChange: (value: string) => void;
  statusFilter: ProvidersStatusFilter;
  onStatusFilterChange: (value: ProvidersStatusFilter) => void;
  groups: Group[];
  visibleCount: number;
  totalCount: number;
  anyExpanded: boolean;
  onToggleExpandAll: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="flex w-full flex-col gap-2 sm:flex-row sm:flex-wrap sm:items-center">
      <div className="flex min-w-0 flex-1 items-center gap-1.5 sm:min-w-[16rem]">
        <TableToolbarSearch
          containerClassName="min-w-0 flex-1"
          placeholder={t("providers.searchPlaceholder")}
          aria-label={t("providers.searchPlaceholder")}
          autoComplete="off"
          spellCheck={false}
          value={search}
          onChange={(event) => onSearchChange(event.target.value)}
          onClear={() => onSearchChange("")}
          onKeyDown={(event) => {
            if (event.key === "Escape" && !event.nativeEvent.isComposing)
              onSearchChange("");
          }}
        />
        <ProvidersSearchHelpPopover />
      </div>

      <div className="flex flex-wrap items-center gap-2">
        {features.groups && groups.length > 0 ? (
          <Select value={groupFilter} onValueChange={onGroupFilterChange}>
            <SelectTrigger
              className="h-9 min-w-0 flex-1 text-xs sm:w-40 sm:flex-none"
              aria-label={t("providers.filterByGroup")}
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={ALL_GROUPS_VALUE}>
                {t("providers.allGroups")}
              </SelectItem>
              {groups.map((group) => (
                <SelectItem key={group.id} value={group.id}>
                  <span className="flex items-center gap-1.5">
                    <span className="truncate">{group.name}</span>
                    <span className="font-mono text-[11px] text-muted-foreground tabular-nums">
                      {group.billing_ratio}×
                    </span>
                  </span>
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        ) : null}

        <div className="order-last w-full sm:order-none sm:w-auto">
          <SegmentedControl
            value={statusFilter}
            onChange={onStatusFilterChange}
            options={STATUS_FILTER_OPTIONS}
            label={(option) => t(STATUS_FILTER_KEYS[option])}
            ariaLabel={t("providers.filterByStatus")}
            className="w-full justify-between sm:w-auto [&>button]:flex-1 sm:[&>button]:flex-none"
          />
        </div>

        {visibleCount > 0 ? (
          <ExpandAllToggleButton
            anyExpanded={anyExpanded}
            onToggle={onToggleExpandAll}
          />
        ) : null}

        <span
          role="status"
          className="ml-auto shrink-0 text-xs tabular-nums text-muted-foreground sm:ml-1"
        >
          {visibleCount} / {totalCount}
        </span>
      </div>
    </div>
  );
}

/** Desktop column header grid shared with ProviderCard rows. */
export function ProvidersTableHeader() {
  const { t } = useTranslation();
  return (
    <div
      className={cn(
        "hidden items-center gap-x-4 border-b bg-muted/40 px-4 py-2 text-xs font-medium text-muted-foreground md:grid",
        PROVIDER_COLUMNS,
      )}
    >
      <span>{t("groups.position")}</span>
      <span>Provider</span>
      {features.groups && <span>{t("apiKeys.groupColumn")}</span>}
      <span className="text-right">{t("providers.trafficColumn")}</span>
      <span className="text-center">{t("common.status")}</span>
      <span className="text-right">{t("common.actions")}</span>
    </div>
  );
}
