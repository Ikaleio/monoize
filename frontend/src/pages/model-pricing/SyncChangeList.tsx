import { useTranslation } from "react-i18next";
import { TableVirtuoso, Virtuoso } from "react-virtuoso";
import type { TFunction } from "i18next";
import { ChevronDown } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import {
  VirtualTableCell,
  VirtualTableHeaderCell,
} from "@/components/ui/data-table-shell";
import { useMediaQuery } from "@/hooks/use-media-query";
import type { PriceSheet, PriceSyncChange } from "@/lib/api";
import { SIDES, activePrices, readSheet } from "./price-form";
import { SOURCE_NAMES, currentRate, formatRate, formatUsdPerM } from "./shared";

const FIELD_LABEL_KEYS: Record<string, string> = {
  official: "modelPricing.sync.price",
  source: "modelPricing.source",
  retired: "modelPricing.status",
};

function formatChangeValue(
  field: string,
  value: unknown,
  t: TFunction,
): string {
  if (value == null) return "—";
  if (field === "retired")
    return t(value ? "modelPricing.retired" : "modelPricing.sync.listed");
  if (field === "source") return SOURCE_NAMES[String(value)] ?? String(value);
  const sheet = value as PriceSheet;
  if (sheet.per_request !== undefined)
    return t("modelPricing.perRequestPrice", {
      price: formatUsdPerM(sheet.per_request),
    });
  const view = { sheet };
  const rules = activePrices(readSheet(sheet)).rules.length;
  const prices = SIDES.map((side) =>
    formatRate(currentRate(view, side), t),
  ).join(" · ");
  return rules ? `${prices} · ${t("modelPricing.rules")} ${rules}` : prices;
}

/** MP-A6 diff text of each field: `old → new` for updates, the value otherwise. */
function changedFields(change: PriceSyncChange, t: TFunction) {
  const values = change.kind === "delete" ? change.before : change.after;
  const fields =
    change.kind === "update"
      ? (change.fields ?? [])
      : Object.keys(values ?? {});
  return fields.map((field) => ({
    field,
    text:
      change.kind === "update"
        ? `${formatChangeValue(field, change.before?.[field], t)} → ${formatChangeValue(field, change.after?.[field], t)}`
        : formatChangeValue(field, values?.[field], t),
  }));
}

function ChangeDetail({ change }: { change: PriceSyncChange }) {
  const { t } = useTranslation();
  const fields = changedFields(change, t);
  if (fields.length === 0) return <>—</>;
  return (
    <ul className="space-y-0.5">
      {fields.map(({ field, text }) => (
        <li key={field}>
          {FIELD_LABEL_KEYS[field] ? t(FIELD_LABEL_KEYS[field]) : field}: {text}
        </li>
      ))}
      {change.customized && (
        <li className="text-muted-foreground">
          {t("modelPricing.sync.customized")}
        </li>
      )}
    </ul>
  );
}

function ChangeKind({ change }: { change: PriceSyncChange }) {
  const { t } = useTranslation();
  return (
    <Badge
      variant={change.kind === "delete" ? "destructive" : "secondary"}
      className="shrink-0 text-sm max-md:text-xs"
    >
      {t(`modelPricing.sync.kind.${change.kind}`)}
    </Badge>
  );
}

/** The ID and the main field of a change on a phone. A tap shows the full model ID and every field. */
function CompactChange({ change }: { change: PriceSyncChange }) {
  const { t } = useTranslation();
  const fields = changedFields(change, t);
  const main = fields.find(({ field }) => field === "official") ?? fields[0];
  return (
    <details className="group border-b">
      <summary className="flex min-h-11 cursor-pointer list-none items-center gap-2 px-3 py-1.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring">
        <div className="min-w-0 flex-1 font-mono">
          <p className="line-clamp-2 break-all text-sm group-open:line-clamp-none">
            {change.model_id}
          </p>
          <p className="truncate text-xs text-muted-foreground group-open:hidden">
            {main?.text ?? "—"}
          </p>
        </div>
        <ChangeKind change={change} />
        <ChevronDown
          aria-hidden
          className="size-4 shrink-0 text-muted-foreground group-open:rotate-180"
        />
      </summary>
      <div className="break-words px-3 pb-2 font-mono text-xs text-muted-foreground">
        <ChangeDetail change={change} />
      </div>
    </details>
  );
}

const changeKey = (_: number, change: PriceSyncChange) =>
  `${change.kind}:${change.model_id}`;

export function SyncChangeList({ changes }: { changes: PriceSyncChange[] }) {
  const { t } = useTranslation();
  const compact = useMediaQuery("(max-width: 767px)");
  if (compact)
    return (
      <Virtuoso
        data={changes}
        computeItemKey={changeKey}
        itemContent={(_, change) => <CompactChange change={change} />}
      />
    );
  return (
    <TableVirtuoso
      className="scrollbar-gutter-stable [&_table]:w-full [&_table]:table-fixed [&_th]:border-b [&_td]:border-b"
      data={changes}
      computeItemKey={changeKey}
      fixedHeaderContent={() => (
        <tr className="bg-background">
          <VirtualTableHeaderCell className="w-1/3">
            {t("modelPricing.model")}
          </VirtualTableHeaderCell>
          <VirtualTableHeaderCell className="w-24">
            {t("modelPricing.sync.changeKind")}
          </VirtualTableHeaderCell>
          <VirtualTableHeaderCell>
            {t("modelPricing.sync.changedFields")}
          </VirtualTableHeaderCell>
        </tr>
      )}
      itemContent={(_, change) => (
        <>
          <VirtualTableCell className="break-all font-mono text-sm">
            {change.model_id}
          </VirtualTableCell>
          <VirtualTableCell>
            <ChangeKind change={change} />
          </VirtualTableCell>
          <VirtualTableCell className="break-words font-mono text-xs text-muted-foreground">
            <ChangeDetail change={change} />
          </VirtualTableCell>
        </>
      )}
    />
  );
}
