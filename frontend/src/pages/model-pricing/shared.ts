import type { TFunction } from "i18next";
import type { ModelPriceRecord, PriceRate, PriceView } from "@/lib/price-sheet";

// Mirrors the server rule (model-pricing.spec.md MP-U1): non-negative base-10
// decimal string, <= 12 integer digits, <= 9 fractional digits. Values are
// validated and submitted as strings; they never pass through Number().
const USD_DECIMAL_RE = /^(\d{1,12})(?:\.(\d{0,9}))?$|^\.(\d{1,9})$/;

export function isValidUsdDecimal(value: string): boolean {
  return USD_DECIMAL_RE.test(value.trim());
}

/**
 * Shared USD price text for the admin list and the marketplace (design.md §6):
 * the exact stored decimal, trailing zeros trimmed, at least two fractional
 * digits (`$5.00`, `$0.60306`). Null or empty renders as an em dash.
 */
export function formatUsdPerM(value: string | null | undefined): string {
  if (value == null || value.trim() === "") return "—";
  const trimmed = value.trim();
  const [whole, fraction = ""] = trimmed.split(".");
  const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  const cleanFraction = fraction.replace(/0+$/, "").padEnd(2, "0");
  return `$${grouped}.${cleanFraction}`;
}

/** A price with its unit, when it does not count 1M tokens. */
export function formatRate(rate: PriceRate | undefined, t: TFunction): string {
  const price = formatUsdPerM(rate?.price);
  return rate?.unit && rate.price
    ? t("modelPricing.perImagePrice", { price })
    : price;
}

/** A price with its unit in every case, for a place that does not name one. */
export function formatRateWithUnit(
  rate: PriceRate | undefined,
  t: TFunction,
): string {
  const price = formatRate(rate, t);
  return rate?.price && !rate.unit ? `${price} / 1M` : price;
}

/** The current price of the text, or else of the first medium that the model makes. */
export function currentRate(
  { sheet, quote, quote_error }: PriceView,
  side: "input" | "output",
) {
  if (quote_error) return undefined;
  const rates = quote?.rates ?? sheet;
  const rate = [rates?.text, rates?.image, rates?.audio]
    .map((part) => part?.[side])
    .find((each) => each?.price);
  // A missing output price falls back to the input price.
  return rate ?? rates?.text?.input;
}

/** The source whose prices come from the makers of the models. */
export const FIRST_PARTY = "models_dev";

export interface PricingEditorTarget {
  mode: "create" | "edit";
  modelId: string;
  record: ModelPriceRecord | null;
}

export const SOURCE_NAMES: Record<string, string> = {
  models_dev: "models.dev",
  openrouter: "OpenRouter",
  new_api: "new-api",
};

export const MODE_LABELS: Record<string, string> = {
  per_token: "modelPricing.modePerToken",
  per_image: "modelPricing.modePerImage",
  per_request: "modelPricing.modePerRequest",
};
