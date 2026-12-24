import type { ReactNode } from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import {
  MEDIA,
  modeOf,
  type PriceRate,
  type PriceView,
} from "@/lib/price-sheet";
import {
  describeCondition,
  describeFactor,
  describePath,
  isIrrelevant,
} from "./price-conditions";
import { SIDES, amountsOf } from "./price-form";
import { formatRate, formatUsdPerM } from "./shared";

function Row({ name, children }: { name: ReactNode; children: ReactNode }) {
  return (
    <div className="flex justify-between gap-3">
      <span className="text-muted-foreground">{name}</span>
      <span className="font-mono tabular-nums">{children}</span>
    </div>
  );
}

/** The gateway keeps no provider caches alive, so nothing here pays for their storage. */
const isCharged = (path: string) => !path.endsWith(".storage");

function rateRows(rate: PriceRate, side: string, t: TFunction) {
  return Object.entries(amountsOf(rate, side))
    .filter(([path]) => isCharged(path))
    .map(([path, price]) => (
      <Row key={path} name={describePath(path, t)}>
        {formatRate({ price, unit: rate.unit }, t)}
      </Row>
    ));
}

function Overrides({
  rate,
  side,
}: {
  rate: PriceRate | undefined;
  side: string;
}) {
  const { t } = useTranslation();
  const rules = rate?.overrides?.filter(({ when }) => !isIrrelevant(when));
  return rules?.map(({ when, ...item }, index) => (
    <div key={index} className="my-1 border-l pl-2 text-xs">
      {describeCondition(when, t)}
      {rateRows({ unit: rate?.unit, ...item }, side, t)}
    </div>
  ));
}

export function PriceDetails({ record }: { record: PriceView }) {
  const { t } = useTranslation();
  if (record.quote_error)
    return <p className="text-sm">{t("modelPricing.calendarUnavailable")}</p>;
  const { sheet, quote } = record;
  const rates = quote?.rates ?? sheet;
  if (!sheet || !rates) return null;
  const media = MEDIA.filter((medium) => rates[medium]);
  const rules =
    sheet.multipliers?.filter(({ when }) => !isIrrelevant(when)) ?? [];
  return (
    <div className="space-y-3 text-sm">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="font-medium">
          {t(
            modeOf(sheet) === "per_image"
              ? "modelPricing.currentRatesPerImage"
              : "modelPricing.currentRates",
          )}
        </p>
        {quote?.multipliers.map(({ factor }, index) => (
          <span className="font-mono text-xs" key={index}>
            {describeFactor(factor, t)}
          </span>
        ))}
      </div>
      {media.map((medium) => (
        <div key={medium} className="space-y-1 border-t pt-2">
          {media.length > 1 && (
            <p className="font-medium">{describePath(medium, t)}</p>
          )}
          {SIDES.map((side) => (
            <div key={side}>
              {rateRows(rates[medium]?.[side] ?? {}, side, t)}
              <Overrides rate={sheet[medium]?.[side]} side={side} />
            </div>
          ))}
        </div>
      ))}
      {rates.web_search?.price && (
        <Row name={t("modelPricing.searchPrice")}>
          {formatUsdPerM(rates.web_search.price)}
        </Row>
      )}
      {rules.length > 0 && (
        <div className="space-y-1.5 border-t pt-2 text-xs">
          <p className="text-sm font-medium">{t("modelPricing.rules")}</p>
          {rules.map(({ when, factor }, index) => (
            <Row key={index} name={describeCondition(when, t)}>
              {describeFactor(factor, t)}
            </Row>
          ))}
        </div>
      )}
    </div>
  );
}
