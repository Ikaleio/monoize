import { useContext } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { QueryError } from "@/components/ui/query-error";
import { Skeleton } from "@/components/ui/skeleton";
import { cn } from "@/lib/utils";
import type { ServerGroupId } from "./server-entries";
import { ServerSettingRow } from "./server-setting-row";
import { isServerValueCustom } from "./server-values";
import { SETTING_ENTRIES, type SettingEntry } from "./settings-categories";
import { SettingsGroup } from "./settings-layout";
import { SettingsSearchContext } from "./settings-search";
import type { ServerDraft } from "./use-server-settings";

interface ServerGroupProps {
  id: ServerGroupId;
  server: ServerDraft;
  advancedOpen?: boolean;
  onAdvancedOpenChange?: (open: boolean) => void;
}

/**
 * The settings of one server group. Advanced settings are folded, except for those with
 * a saved value of their own. Search shows every match in one list.
 */
export function ServerGroup({
  id,
  server,
  advancedOpen = false,
  onAdvancedOpenChange,
}: ServerGroupProps) {
  const { t } = useTranslation();
  const matches = useContext(SettingsSearchContext);
  const { data } = server;
  const entries = SETTING_ENTRIES.filter(
    (entry: SettingEntry) =>
      entry.group === id && (matches === null || matches.has(entry.id)),
  );
  if (entries.length === 0) return null;

  if (!data) {
    return (
      <SettingsGroup id={id}>
        {server.failed ? (
          <QueryError onRetry={server.retry} retrying={server.retrying} />
        ) : (
          entries.slice(0, 4).map((entry) => (
            <div key={entry.id} className="px-4 py-4 sm:px-6">
              <Skeleton className="h-9 w-full" />
            </div>
          ))
        )}
      </SettingsGroup>
    );
  }

  const folded = (entry: SettingEntry) =>
    matches === null &&
    entry.advanced === true &&
    !isServerValueCustom(data, entry.id);
  const advanced = entries.filter(folded);
  const rows = (items: readonly SettingEntry[]) => (
    <fieldset disabled={server.saving} className="min-w-0 divide-y">
      {items.map((entry) => (
        <ServerSettingRow key={entry.id} id={entry.id} server={server} />
      ))}
    </fieldset>
  );

  return (
    <>
      <SettingsGroup id={id}>
        {rows(entries.filter((entry) => !folded(entry)))}
      </SettingsGroup>
      {advanced.length > 0 ? (
        <div className="flex min-w-0 flex-col gap-3">
          <Button
            type="button"
            variant="ghost"
            className="-ml-3 w-fit gap-2 px-3 text-muted-foreground max-md:h-11"
            aria-expanded={advancedOpen}
            onClick={() => onAdvancedOpenChange?.(!advancedOpen)}
          >
            <ChevronDown
              aria-hidden="true"
              className={cn(
                "transition-transform motion-reduce:transition-none",
                !advancedOpen && "-rotate-90",
              )}
            />
            {t("settings.advancedServer", { count: advanced.length })}
          </Button>
          {advancedOpen ? (
            <Card className="overflow-clip [container-type:inline-size]">
              {rows(advanced)}
            </Card>
          ) : null}
        </div>
      ) : null}
    </>
  );
}
