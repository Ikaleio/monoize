import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Lock } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { QueryError } from "@/components/ui/query-error";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { Skeleton } from "@/components/ui/skeleton";
import { cn } from "@/lib/utils";
import { ChoiceList } from "./choice-list";
import type { PlaygroundRouting, SourceOption } from "./use-playground-routing";

const sections = ["channels", "groups", "keys"] as const;

function SourceLabel({ option }: { option: SourceOption }) {
  const { t } = useTranslation();
  const { label, group, detail, disabledChannel } = option;
  return (
    <>
      <div className="flex items-center gap-1.5">
        <span
          className={cn(
            "font-medium",
            disabledChannel == null ? "truncate" : "min-w-0 break-words",
          )}
        >
          {label}
        </span>
        {group && (
          <span className="shrink-0 font-mono text-xs text-muted-foreground">
            {group.billing_ratio}×
          </span>
        )}
        {group && !group.user_selectable && (
          <Badge variant="outline" className="shrink-0 gap-1">
            <Lock className="size-3" />
            {t("groups.privateBadge")}
          </Badge>
        )}
        {disabledChannel && (
          <Badge variant="secondary" className="shrink-0">
            {t("common.disabled")}
          </Badge>
        )}
      </div>
      {detail && (
        <p
          className="mt-0.5 truncate text-xs text-muted-foreground"
          title={detail}
        >
          {detail}
        </p>
      )}
    </>
  );
}

interface SourceSelectorProps {
  value: string;
  sources: PlaygroundRouting["sources"];
  onChange: (value: string) => void;
}

export function SourceSelector({
  value,
  sources,
  onChange,
}: SourceSelectorProps) {
  const { t } = useTranslation();
  const [search, setSearch] = useState("");
  const query = search.trim().toLowerCase();
  const { isAdmin, tab, setTab } = sources;
  const options = useMemo(() => {
    if (!query)
      return isAdmin
        ? sources.options.filter((item) => item.tab === tab)
        : sources.options;
    const matches = sources.options.filter(({ label, detail, section }) =>
      `${section} ${label} ${detail ?? ""}`.toLowerCase().includes(query),
    );
    if (!isAdmin) return matches;
    return sections.flatMap((section) =>
      matches.filter((option) => option.tab === section),
    );
  }, [query, tab, isAdmin, sources.options]);
  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <ChoiceList
        listKey={tab}
        options={options}
        value={value}
        onSelect={(next) => {
          const option = options.find(({ value }) => value === next);
          if (isAdmin && option) setTab(option.tab);
          if (search) setSearch("");
          onChange(next);
        }}
        search={search}
        onSearch={setSearch}
        placeholder={t("playground.searchSources")}
        empty={t("playground.noSources")}
        tabs={
          isAdmin &&
          !query && (
            <div className="px-2 pt-2">
              <SegmentedControl
                className="w-full [&_button]:flex-1"
                value={tab}
                options={sections}
                label={(name) => t(`playground.${name}`)}
                ariaLabel={t("playground.chooseSource")}
                onChange={setTab}
              />
            </div>
          )
        }
        render={(option) => <SourceLabel option={option} />}
      />
      {sources.loading && <Skeleton className="mx-3 mb-3 h-6" />}
      {sources.error && <QueryError onRetry={sources.retry} />}
    </div>
  );
}
