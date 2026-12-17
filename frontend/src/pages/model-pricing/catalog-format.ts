import type { PriceDisplaySource } from "./shared";
import type { CatalogCondition, CatalogFactor } from "@/lib/api";

export function catalogPrice(
  record: PriceDisplaySource,
  side: "input" | "output",
) {
  if (record.catalog_quote_error) return null;
  const rates = record.catalog_quote?.rates ?? record.billing_expr;
  return (
    rates?.text?.[side]?.price ??
    rates?.image?.[side]?.price ??
    rates?.audio?.[side]?.price
  );
}

export function describeCondition(
  when: CatalogCondition,
  t: (key: string) => string,
): string {
  const range = when.all as
    { utc_hours?: { gte?: string; lt?: string } }[] | undefined;
  if (
    Object.keys(when).length === 1 &&
    range?.length === 2 &&
    range[0].utc_hours?.gte &&
    range[1].utc_hours?.lt
  ) {
    return range[0].utc_hours.gte + "–" + range[1].utc_hours.lt + " UTC";
  }
  return Object.entries(when)
    .map(([key, value]) => {
      if (key === "not") {
        const inverse = value as CatalogCondition;
        if (
          Object.keys(inverse).length === 1 &&
          (inverse.holiday as { equals?: string })?.equals === "CN"
        )
          return t("modelPricing.excludeCN");
        return "¬(" + describeCondition(inverse, t) + ")";
      }
      if (
        key === "utc_days" &&
        (value as { in?: string[] }).in?.join() === "mon,tue,wed,thu,fri"
      )
        return t("modelPricing.weekdays");

      if (Array.isArray(value))
        return value
          .map((child) => describeCondition(child, t))
          .join(key === "any" ? " / " : " · ");
      const [op, operand] =
        Object.entries(value as Record<string, unknown>)[0] ?? [];
      const operator =
        (
          {
            gt: ">",
            gte: "≥",
            lt: "<",
            lte: "≤",
            equals: "=",
            in: "∈",
          } as Record<string, string>
        )[op] ?? op;
      const label = key === "utc_hours" ? "UTC" : key.replaceAll("_", " ");
      return [
        label,
        operator,
        Array.isArray(operand) ? operand.join(", ") : String(operand),
      ].join(" ");
    })
    .join(" · ");
}

export function describeFactor(factor: CatalogFactor, path = ""): string {
  if (typeof factor === "string")
    return [path, "×" + factor].filter(Boolean).join(" ");
  return Object.entries(factor)
    .map(([key, child]) =>
      describeFactor(child, [path, key].filter(Boolean).join(".")),
    )
    .join(", ");
}
