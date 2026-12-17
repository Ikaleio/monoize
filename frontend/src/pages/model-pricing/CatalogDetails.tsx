import { describeCondition, describeFactor } from "./catalog-format";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import type { CatalogRate } from "@/lib/api";
import { formatUsdPerM, type PriceDisplaySource } from "./shared";

function rateRows(t: TFunction, label: string, rate: Partial<CatalogRate>) {
  const rows = [
    [label, rate.price],
    [t("modelPricing.fieldReasoning"), rate.reasoning],
  ];
  for (const [prefix, cache] of [
    ["", rate.cache],
    ["explicit ", rate.cache?.explicit],
  ] as const) {
    if (!cache) continue;
    rows.push([prefix + t("modelPricing.fieldCacheRead"), cache.read]);
    if (typeof cache.write === "string")
      rows.push([prefix + t("modelPricing.cacheWrite"), cache.write]);
    else
      for (const [ttl, price] of Object.entries(cache.write ?? {}))
        rows.push([prefix + t("modelPricing.cacheWrite") + " · " + ttl, price]);
  }
  return rows.map(
    ([name, price]) =>
      price && (
        <div key={name} className="flex justify-between gap-3">
          <span className="text-muted-foreground">{name}</span>
          <span className="font-mono tabular-nums">{formatUsdPerM(price)}</span>
        </div>
      ),
  );
}

export function CatalogDetails({ record }: { record: PriceDisplaySource }) {
  const { t } = useTranslation();
  if (record.catalog_quote_error)
    return <p className="text-sm">{t("modelPricing.calendarUnavailable")}</p>;
  const cost = record.billing_expr;
  const rates = record.catalog_quote?.rates ?? cost;
  if (!cost || !rates) return null;
  return (
    <div className="space-y-3 text-sm">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="font-medium">{t("modelPricing.currentRates")}</p>
        {record.catalog_quote?.multipliers.map((m, i) => (
          <span className="font-mono text-xs" key={i}>
            {describeFactor(m.factor)}
          </span>
        ))}
      </div>
      {(["text", "image", "audio", "video"] as const).map(
        (key) =>
          rates[key] && (
            <div key={key} className="space-y-1 border-t pt-2">
              {(key !== "text" ||
                rates.audio ||
                rates.image ||
                rates.video) && (
                <p className="font-medium">
                  {t("requestLogs.billingModality")} · {key}
                </p>
              )}
              {(["input", "output"] as const).map((side) => {
                const rate = rates[key]?.[side];
                const label = t(
                  side === "input" ? "requestLogs.input" : "requestLogs.output",
                );
                return (
                  rate && (
                    <div key={side}>
                      {rateRows(t, label, rate)}
                      {cost[key]?.[side]?.overrides?.map((rule, i) => (
                        <div key={i} className="my-1 border-l pl-2 text-xs">
                          <span>{describeCondition(rule.when, t)}</span>
                          {rateRows(t, label, rule)}
                        </div>
                      ))}
                    </div>
                  )
                );
              })}
            </div>
          ),
      )}
      {rates.web_search && rateRows(t, "web_search / 1K", rates.web_search)}
      {cost.web_search?.overrides?.map((rule, i) => (
        <div key={i} className="border-l pl-2 text-xs">
          {describeCondition(rule.when, t)}
          {rateRows(t, "web_search / 1K", rule)}
        </div>
      ))}
      {!!cost.multipliers?.length && (
        <div className="space-y-1.5 border-t pt-2">
          <p className="font-medium">{t("modelPricing.rules")}</p>
          {cost.multipliers.map((rule, index) => (
            <div
              key={index}
              className="flex flex-wrap justify-between gap-1 text-xs"
            >
              <span className="text-muted-foreground">
                {describeCondition(rule.when, t)}
              </span>
              <span className="font-mono">{describeFactor(rule.factor)}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
