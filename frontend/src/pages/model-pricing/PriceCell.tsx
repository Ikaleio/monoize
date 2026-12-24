import { useTranslation } from "react-i18next";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { modeOf, type PriceView } from "@/lib/price-sheet";
import { PriceDetails } from "./PriceDetails";
import { currentRate, formatRate, formatUsdPerM } from "./shared";

/** A non-interactive price pair for a disclosure button. */
export function PriceSummary({ record }: { record: PriceView }) {
  const { t } = useTranslation();
  if (record.sheet?.per_request !== undefined)
    return <PriceCell record={record} side="input" />;
  return (
    <>
      {t("requestLogs.input")} {formatRate(currentRate(record, "input"), t)} ·{" "}
      {t("requestLogs.output")} {formatRate(currentRate(record, "output"), t)}
      {record.sheet && modeOf(record.sheet) === "per_token" && " / 1M"}
    </>
  );
}

/**
 * Input or output price cell shared by the admin price list and the marketplace. A price per request
 * stands on the input side. The input price opens the whole sheet.
 */
export function PriceCell({
  record,
  side,
}: {
  record: PriceView;
  side: "input" | "output";
}) {
  const { t } = useTranslation();
  const perRequest = record.sheet?.per_request;
  if (perRequest !== undefined)
    return (
      <span className="tabular-nums">
        {side === "output"
          ? "—"
          : t("modelPricing.perRequestPrice", {
              price: formatUsdPerM(perRequest),
            })}
      </span>
    );
  const price = formatRate(currentRate(record, side), t);
  if (side === "output" || !record.sheet)
    return <span className="tabular-nums">{price}</span>;
  return (
    <Popover>
      <PopoverTrigger asChild>
        <button
          type="button"
          className="rounded-sm tabular-nums underline decoration-dotted underline-offset-4 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          {price}
        </button>
      </PopoverTrigger>
      <PopoverContent className="max-h-[70dvh] w-[min(24rem,calc(100vw-2rem))] overflow-y-auto">
        <PriceDetails record={record} />
      </PopoverContent>
    </Popover>
  );
}
