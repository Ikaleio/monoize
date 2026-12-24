import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { formatDateTime } from "@/lib/format-time";
import type { CatalogMultiplier, PriceCondition } from "@/lib/price-sheet";
import {
  describeCondition,
  describeFactor,
} from "@/pages/model-pricing/price-conditions";
import { asObject, readNumber } from "./utils";

function Fact({ name, children }: { name: string; children: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-3">
      <span>{name}</span>
      <span className="font-mono">{children}</span>
    </div>
  );
}

/** Which price a request was charged by, and the rules that changed it. */
export function PriceFacts({
  snapshot,
}: {
  snapshot: Record<string, unknown>;
}) {
  const { t } = useTranslation();
  const origin = asObject(snapshot.catalog_origin);
  const source =
    typeof origin?.provider === "string"
      ? `${origin.provider} / ${origin.id}`
      : null;
  const overrides = (snapshot.applied_overrides ?? []) as {
    when: PriceCondition;
  }[];
  const multipliers = (snapshot.applied_multipliers ??
    []) as CatalogMultiplier[];
  // Input and output have overrides of their own for one and the same condition.
  const replaced = new Set(
    overrides.map(({ when }) => describeCondition(when, t)),
  );
  // Only charges from before 2.0 have one.
  const tier = readNumber(snapshot.applied_tier_index);
  return (
    <>
      {snapshot.custom_price === true ? (
        <Fact name={t("modelPricing.source")}>{t("modelPricing.custom")}</Fact>
      ) : (
        source && <Fact name={t("modelPricing.source")}>{source}</Fact>
      )}
      {typeof snapshot.priced_at === "string" && (
        <Fact name={t("modelPricing.pricedAt")}>
          {formatDateTime(snapshot.priced_at)}
        </Fact>
      )}
      {[...replaced].map((condition) => (
        <Fact key={condition} name={condition}>
          {t("modelPricing.kindPrices")}
        </Fact>
      ))}
      {multipliers.map(({ when, factor }, index) => (
        <Fact key={index} name={describeCondition(when, t)}>
          {describeFactor(factor, t)}
        </Fact>
      ))}
      {tier != null && (
        <Fact name={t("requestLogs.appliedTier")}>{tier + 1}</Fact>
      )}
    </>
  );
}
