import { memo, useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { CircleHelp } from "lucide-react";
import * as features from "@/features";
import { TableToolbarSearch } from "@/components/ui/data-table-shell";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { useFilterInput } from "@/hooks/use-filter-input";
import { LOG_SEARCH_DELAY_MS, formatLogSearch, parseLogSearch, type LogTerms } from "./search";

/** Keep the draft independent of incoming rows and preserve spelling while its filters are equivalent. */
export const LogSearchBox = memo(function LogSearchBox({
  terms,
  isAdmin,
  onApply,
  onPreview,
}: {
  terms: LogTerms;
  isAdmin: boolean;
  onApply: (terms: LogTerms) => void;
  onPreview: (terms: LogTerms | undefined) => void;
}) {
  const { t } = useTranslation();
  const [invalidSearch, setInvalidSearch] = useState<string | null>(null);
  const parse = useCallback((value: string) => {
    const next = parseLogSearch(value, isAdmin);
    if (next && terms.username && next.username !== terms.username && next.api_key_id === terms.api_key_id) {
      delete next.api_key_id;
    }
    return next;
  }, [isAdmin, terms.username, terms.api_key_id]);
  const search = useFilterInput(
    formatLogSearch(terms),
    (value) => {
      const next = parse(value);
      setInvalidSearch(next ? null : value);
      if (next) onApply(next);
    },
    (value) => {
      const parsed = parseLogSearch(value, isAdmin);
      return parsed ? formatLogSearch(parsed) : value.trim();
    },
    LOG_SEARCH_DELAY_MS,
  );
  useEffect(() => {
    onPreview(search.draft === undefined ? undefined : parse(search.draft));
  }, [search.draft, parse, onPreview]);
  const invalid =
    invalidSearch !== null && invalidSearch === search.input.value.trim();
  const clearSearch = () => {
    search.reset();
    setInvalidSearch(null);
    onApply({});
  };

  return (
    <div className="min-w-0 basis-full sm:basis-80 sm:grow">
      <div className="flex items-center gap-1">
        <TableToolbarSearch
          containerClassName="min-w-0 flex-1"
          className="focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50"
          placeholder={t("requestLogs.searchPlaceholder")}
          aria-label={t("requestLogs.searchPlaceholder")}
          aria-invalid={invalid}
          spellCheck={false}
          autoComplete="off"
          title={search.input.value || undefined}
          {...search.input}
          onKeyDown={(event) => {
            if (event.key === "Escape" && !event.nativeEvent.isComposing)
              clearSearch();
            else search.input.onKeyDown(event);
          }}
          onClear={clearSearch}
        />
        <Popover>
          <PopoverTrigger asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label={t("requestLogs.searchHelp")}
            >
              <CircleHelp />
            </Button>
          </PopoverTrigger>
          <PopoverContent
            align="end"
            collisionPadding={12}
            className="max-h-[70dvh] w-96 max-w-[calc(100vw-1.5rem)] space-y-2 overflow-auto text-sm"
          >
            <code className="block rounded-md bg-muted p-2">
              14:30-14:35 gpt 12,345 out:321
            </code>
            <p>{t("requestLogs.searchTime")}</p>
            <p>{t("requestLogs.searchCounts")}</p>
            <p>{t("requestLogs.searchIds")}</p>
            <code className="block break-words text-xs">
              model:gpt,claude status:error range:24h{features.apiKeys && " key:ID"}
              {features.accounts && isAdmin && " user:alice"}
              {isAdmin && " channel:ID"}
            </code>
          </PopoverContent>
        </Popover>
      </div>

      {invalid && (
        <p role="alert" className="mt-1 text-sm text-error-foreground">
          {t("requestLogs.searchInvalid")}
        </p>
      )}
    </div>
  );
});
