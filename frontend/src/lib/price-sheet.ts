/** Prices in the form of models.dev v2. Amounts are exact decimal strings in USD per 1M tokens. */
export const MEDIA = ["text", "image", "audio", "video"] as const;
export type Medium = (typeof MEDIA)[number];

export type PriceCondition = Record<string, unknown>;
export type PriceFactor = string | { [scope: string]: PriceFactor };

export interface CatalogMultiplier {
  when: PriceCondition;
  factor: PriceFactor;
}

type CacheWrite = string | Record<string, string>;

export interface PriceRate {
  /** Counts images instead of 1M tokens. Only a rate for images has it. */
  unit?: "image";
  price?: string;
  reasoning?: string;
  cache?: {
    read?: string;
    write?: CacheWrite;
    explicit?: { read?: string; write?: CacheWrite };
  };
  overrides?: (PriceRate & { when: PriceCondition })[];
}

export interface PriceSheet extends Partial<
  Record<Medium, { input?: PriceRate; output?: PriceRate }>
> {
  /** USD per request. Excludes every other member. */
  per_request?: string;
  /** USD per 1K searches. */
  web_search?: PriceRate;
  multipliers?: CatalogMultiplier[];
}

/** The sheet that charges, and what it comes to right now. */
export interface PriceView {
  sheet: PriceSheet | null;
  quote?: { rates: PriceSheet; multipliers: CatalogMultiplier[] };
  quote_error?: string;
}

export interface ModelPriceRecord extends Omit<PriceView, "sheet"> {
  model_id: string;
  official: PriceSheet | null;
  source: string | null;
  origin: Record<string, unknown>;
  /** The source no longer lists the model, so its official sheet charges nobody. */
  retired: boolean;
  custom: PriceSheet | null;
  /** The official sheet when the custom one was saved. */
  basis: PriceSheet | null;
  enabled: boolean;
  updated_at: string;
}

/** An omitted member stays as it is. A `custom` of null goes back to the official sheet. */
export interface SaveModelPriceInput {
  custom?: PriceSheet | null;
  enabled?: boolean;
}

type MediumCounts = Partial<Record<Medium, number>>;

export interface PriceEstimateInput {
  sheet: PriceSheet;
  counts?: {
    input: number;
    cache_read: number;
    output: number;
    input_by_medium?: MediumCounts;
    output_by_medium?: MediumCounts;
  };
  images?: {
    input: number;
    output: number;
    quality?: string;
    resolution?: string;
  };
  at?: string;
  service_tier?: string;
}

export interface PriceEstimate {
  charge_nano: string;
  line_items: Record<string, unknown>[];
  overrides: { when: PriceCondition }[];
  multipliers: CatalogMultiplier[];
}

export function officialSheet(record: ModelPriceRecord): PriceSheet | null {
  return record.retired ? null : record.official;
}

export function priceView(record: ModelPriceRecord): PriceView {
  const { quote, quote_error } = record;
  return { sheet: record.custom ?? officialSheet(record), quote, quote_error };
}

export type PriceMode = "per_token" | "per_image" | "per_request";

export const isPerImage = (sheet: PriceSheet) =>
  !!(sheet.image?.input?.unit ?? sheet.image?.output?.unit);

export function modeOf(sheet: PriceSheet | null): PriceMode {
  if (sheet?.per_request !== undefined) return "per_request";
  return sheet && isPerImage(sheet) && !sheet.text ? "per_image" : "per_token";
}

/** Whether requests can be billed by this record. Any other model counts as unpriced. */
export function isApplicable(record: ModelPriceRecord): boolean {
  return (
    record.enabled && priceView(record).sheet !== null && !record.quote_error
  );
}

/** Compares without the order of members, which the server does not keep. */
export function isSameSheet(left: unknown, right: unknown): boolean {
  if (left === right) return true;
  if (!left || !right || typeof left !== "object" || typeof right !== "object")
    return false;
  const keys = Object.keys(left);
  return (
    Array.isArray(left) === Array.isArray(right) &&
    keys.length === Object.keys(right).length &&
    keys.every((key) => isSameSheet(left[key as never], right[key as never]))
  );
}

/** What the operator does not know yet about the official price behind a custom one. */
export function officialNews(
  record: ModelPriceRecord,
): "new" | "changed" | null {
  const official = officialSheet(record);
  if (!record.custom || !official || isSameSheet(record.basis, official))
    return null;
  return record.basis ? "changed" : "new";
}
