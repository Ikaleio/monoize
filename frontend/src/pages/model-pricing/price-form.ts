import {
  MEDIA,
  isPerImage,
  modeOf,
  type CatalogMultiplier,
  type Medium,
  type PriceCondition,
  type PriceFactor,
  type PriceMode,
  type PriceRate,
  type PriceSheet,
} from "@/lib/price-sheet";
import { TERMS, readTerms } from "./price-conditions";

export type Side = "input" | "output";
export const SIDES: readonly Side[] = ["input", "output"];

/** The amounts of a rate by their path, such as `cache.write.1h`. */
export type Amounts = Record<string, string>;
/** The amounts of a medium. Their paths start with the side. */
export type MediumAmounts = Partial<Record<Medium, Amounts>>;

export interface PriceRule {
  id: number;
  when: PriceCondition;
  /** Which of the two members below applies. The other one waits for a switch back. */
  kind: "prices" | "factors";
  /** Replace the base prices. */
  prices: MediumAmounts;
  /** Multiply all prices. Amounts by their path from the root. The path `*` covers all media. */
  factors: Amounts;
  /** Replaces the price for searches. */
  search?: string;
}

/** The prices of each mode stay apart, so that a switch and back loses nothing. */
export interface PriceForm {
  mode: PriceMode;
  perRequest: string;
  /** Prices for tokens, with their rules. */
  media: MediumAmounts;
  search: string;
  rules: PriceRule[];
  /** Prices for images by the piece, with their rules. */
  pictures: Amounts;
  pictureRules: PriceRule[];
}

/** The prices and the rules that the mode uses. */
export function activePrices(form: PriceForm): {
  media: MediumAmounts;
  rules: PriceRule[];
} {
  if (form.mode === "per_image")
    return { media: { image: form.pictures }, rules: form.pictureRules };
  return { media: form.media, rules: form.rules };
}

let lastId = 0;

export function newRule(
  when: PriceCondition,
  kind: PriceRule["kind"],
): PriceRule {
  return { id: ++lastId, when, kind, prices: {}, factors: { "*": "" } };
}

/** The amounts of a rate by their path. */
export function amountsOf(rate: PriceRate | undefined, path: string): Amounts {
  const amounts: Amounts = {};
  flatten(rate, path, amounts);
  return amounts;
}

function flatten(node: unknown, path: string, into: Amounts) {
  if (typeof node === "string") into[path] = node;
  else
    for (const [key, child] of Object.entries(node ?? {}))
      if (key !== "when" && key !== "overrides" && key !== "unit")
        flatten(child, path ? `${path}.${key}` : key, into);
}

type Tree = { [key: string]: string | Tree };

function unflatten(amounts: Amounts): Tree {
  const root: Tree = {};
  const paths = Object.keys(amounts).filter((path) => amounts[path].trim());
  for (const path of paths) {
    // A price for every lifetime cannot stand next to the price of one, so it becomes the shortest.
    const isSplit = paths.some((other) => other.startsWith(path + "."));
    const keys = (isSplit ? path + ".5m" : path).split(".");
    const last = keys.pop()!;
    let node = root;
    for (const key of keys) node = (node[key] ??= {}) as Tree;
    if (!isSplit || node[last] === undefined) node[last] = amounts[path].trim();
  }
  return root;
}

const mediaOf = (sheet: PriceSheet) => MEDIA.filter((medium) => sheet[medium]);

const factorKind = (factors: Amounts, media: readonly Medium[]) => {
  const paths = Object.keys(factors);
  const isEven = new Set(Object.values(factors)).size === 1;
  const isWhole =
    paths.length === media.length && media.every((medium) => medium in factors);
  return isEven && isWhole ? "*" : null;
};

function readFactor(factor: PriceFactor, media: readonly Medium[]): Amounts {
  if (typeof factor === "string") return { "": factor };
  const factors: Amounts = {};
  flatten(factor, "", factors);
  return factorKind(factors, media)
    ? { "*": Object.values(factors)[0] }
    : factors;
}

function writeFactor(factors: Amounts, media: readonly Medium[]): PriceFactor {
  if ("" in factors) return factors[""].trim();
  if ("*" in factors)
    return Object.fromEntries(
      media.map((medium) => [medium, factors["*"].trim()]),
    );
  return unflatten(factors) as PriceFactor;
}

/** Groups the overrides of all rates by condition. Each rate keeps the order of its own. */
function readOverrides(sheet: PriceSheet): PriceRule[] {
  const rules: PriceRule[] = [];
  const collect = (
    rate: PriceRate | undefined,
    add: (rule: PriceRule, item: PriceRate) => void,
  ) => {
    let from = 0;
    for (const { when, ...item } of rate?.overrides ?? []) {
      const key = JSON.stringify(when);
      let at = rules.findIndex(
        (rule, i) => i >= from && JSON.stringify(rule.when) === key,
      );
      if (at < 0) at = rules.push(newRule(when, "prices")) - 1;
      add(rules[at], item);
      from = at + 1;
    }
  };
  for (const medium of mediaOf(sheet))
    for (const side of SIDES)
      collect(sheet[medium]?.[side], (rule, item) =>
        flatten(item, side, (rule.prices[medium] ??= {})),
      );
  collect(sheet.web_search, (rule, item) => (rule.search = item.price));
  return rules;
}

const KNOWN =
  /^(context|quality|resolution|service_tier|region|date|batch|utc_hours|utc_days|holiday|search_context_size|all|any|not)$/;

/** Whether the form can show everything in a sheet, and the gateway can charge by it. */
export function isEditable(sheet: PriceSheet): boolean {
  const conditions: PriceCondition[] = [];
  let hasOtherUnit = false;
  JSON.stringify(sheet, (key, value) => {
    if (key === "when") conditions.push(value);
    if (key === "unit" && value !== "image") hasOtherUnit = true;
    return value;
  });
  const isKnown = (when: PriceCondition): boolean =>
    Object.entries(when).every(([name, term]) => {
      if (name === "all" || name === "any")
        return (term as PriceCondition[]).every(isKnown);
      return (
        KNOWN.test(name) && (name !== "not" || isKnown(term as PriceCondition))
      );
    });
  const { input, output } = sheet.image ?? {};
  const isWhole =
    modeOf(sheet) === "per_image" &&
    [input, output].every((rate) => !rate || rate.unit);
  return (
    !hasOtherUnit &&
    conditions.every(isKnown) &&
    (isWhole || !isPerImage(sheet))
  );
}

/** `isMaker`: the sheet lists every fee, so one that it lacks is free and not merely unknown. */
export function readSheet(
  sheet: PriceSheet | null,
  isMaker = false,
): PriceForm {
  const form: PriceForm = {
    mode: modeOf(sheet),
    perRequest: sheet?.per_request ?? "",
    media: { text: {} },
    search: sheet?.web_search?.price ?? (isMaker && sheet?.text ? "0" : ""),
    rules: [],
    pictures: {},
    pictureRules: [],
  };
  if (!sheet || form.mode === "per_request") return form;
  const media = mediaOf(sheet);
  const rules = [
    ...readOverrides(sheet),
    ...(sheet.multipliers ?? []).map(({ when, factor }) => ({
      ...newRule(when, "factors"),
      factors: readFactor(factor, media),
    })),
  ];
  const amounts = (medium: Medium): Amounts =>
    Object.assign(
      {},
      ...SIDES.map((side) => amountsOf(sheet[medium]?.[side], side)),
    );
  if (form.mode === "per_image")
    return { ...form, pictures: amounts("image"), pictureRules: rules };
  for (const medium of media) form.media[medium] = amounts(medium);
  return { ...form, rules };
}

/**
 * The last match wins. So a rule with more conditions has to follow one with fewer, and a higher
 * bound a lower one. A rule with a condition that the editor cannot change keeps its place.
 */
function inOrder(rules: PriceRule[]): PriceRule[] {
  const known = rules
    .map((rule) => ({ rule, ...readTerms(rule.when) }))
    .filter(({ rest }) => Object.keys(rest).length === 0)
    .map((entry) => ({
      ...entry,
      count: TERMS.filter((name) => entry[name]).length,
    }));
  known.sort((a, b) => a.count - b.count);
  // Only bounds next to the same other conditions compare.
  const companyOf = ({ rule }: { rule: PriceRule }) =>
    JSON.stringify({ ...readTerms(rule.when), context: undefined });
  const byBound = known.filter(({ context }) => context);
  byBound.sort((a, b) => a.context!.tokens - b.context!.tokens);
  const sorted = known.map((entry) => {
    if (!entry.context) return entry.rule;
    const next = byBound.findIndex(
      (other) => companyOf(other) === companyOf(entry),
    );
    return byBound.splice(next, 1)[0].rule;
  });
  const isKnown = new Set(sorted);
  return rules.map((rule) => (isKnown.has(rule) ? sorted.shift()! : rule));
}

export function writeSheet(form: PriceForm): PriceSheet {
  if (form.mode === "per_request")
    return { per_request: form.perRequest.trim() };
  const { media: amounts, rules } = activePrices(form);
  const isPiece = form.mode === "per_image";
  const sheet: PriceSheet = {};
  const overrides = inOrder(rules.filter((rule) => rule.kind === "prices"));
  for (const medium of MEDIA) {
    const sides = unflatten(amounts[medium] ?? {}) as Partial<
      Record<Side, PriceRate>
    >;
    for (const { when, prices } of overrides) {
      const changed = unflatten(prices[medium] ?? {}) as Partial<
        Record<Side, PriceRate>
      >;
      for (const side of SIDES)
        if (sides[side] && changed[side])
          (sides[side].overrides ??= []).push({ when, ...changed[side] });
    }
    if (isPiece)
      for (const side of SIDES) if (sides[side]) sides[side].unit = "image";
    if (Object.keys(sides).length) sheet[medium] = sides;
  }
  const search = isPiece ? "" : form.search.trim();
  if (search) {
    sheet.web_search = { price: search };
    const replaced = rules.filter((rule) => rule.search?.trim());
    if (replaced.length)
      sheet.web_search.overrides = replaced.map((rule) => ({
        when: rule.when,
        price: rule.search!.trim(),
      }));
  }
  const media = mediaOf(sheet);
  const multipliers: CatalogMultiplier[] = rules
    .filter((rule) => rule.kind === "factors")
    .map(({ when, factors }) => ({
      when,
      factor: writeFactor(factors, media),
    }));
  if (multipliers.length) sheet.multipliers = multipliers;
  return sheet;
}
