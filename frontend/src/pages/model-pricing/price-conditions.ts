import type { TFunction } from "i18next";
import type { PriceCondition, PriceFactor } from "@/lib/price-sheet";

type Term = Record<string, unknown>;
const WEEKDAYS = "mon,tue,wed,thu,fri";
const key = (name: string) => `modelPricing.conditions.${name}`;

/** Batches never reach the gateway, so a rule about them only takes up space. */
export const isIrrelevant = (when: PriceCondition) =>
  (when.batch as Term | undefined)?.equals === true;

/** Times of day in UTC. A window with `to` before `from` ends on the next day. */
export interface Hours {
  from: string;
  to: string;
  weekdays: boolean;
}

function readHours({ all, any, utc_days }: PriceCondition): Hours | null {
  const range = (all ?? any) as
    { utc_hours?: { gte?: string; lt?: string } }[] | undefined;
  const from = range?.[0]?.utc_hours?.gte;
  const to = range?.[1]?.utc_hours?.lt;
  const days = (utc_days as { in?: string[] } | undefined)?.in?.join();
  const isKnown =
    !(all && any) && (days === undefined ? !utc_days : days === WEEKDAYS);
  if (range?.length !== 2 || !from || !to || !isKnown) return null;
  return {
    from,
    to: to === "24:00" ? "00:00" : to,
    weekdays: days !== undefined,
  };
}

function writeHours({ from, to, weekdays }: Hours): PriceCondition {
  const end = to === "00:00" ? "24:00" : to;
  const range = [{ utc_hours: { gte: from } }, { utc_hours: { lt: end } }];
  return {
    ...(from < end ? { all: range } : { any: range }),
    ...(weekdays ? { utc_days: { in: WEEKDAYS.split(",") } } : {}),
  };
}

/** What the editor can change about a condition. All of the parts have to hold. */
export interface Terms {
  context?: { operator: "gt" | "gte"; tokens: number };
  quality?: string;
  resolution?: string;
  tier?: string;
  hours?: Hours;
  /** Everything else, as it came. */
  rest: PriceCondition;
}

/** `fast` is another name of the first one. */
export const TIERS = ["priority", "flex"] as const;
export const QUALITIES = ["low", "medium", "high"] as const;
export const RESOLUTIONS = ["1k", "1.5k", "2k", "4k"] as const;
export const TERMS = [
  "context",
  "quality",
  "resolution",
  "tier",
  "hours",
] as const;
export type TermName = (typeof TERMS)[number];
/** The conditions that make sense next to a price of that kind. */
export const TERMS_OF = {
  per_token: ["context", "tier", "hours"],
  per_image: ["quality", "resolution", "tier", "hours"],
} as const satisfies Record<string, readonly TermName[]>;
export const NEW_TERMS: Required<Omit<Terms, "rest">> = {
  context: { operator: "gt", tokens: 0 },
  quality: "medium",
  resolution: "2k",
  tier: "priority",
  hours: { from: "00:00", to: "08:00", weekdays: false },
};

/** Lifts the members of an `all` to its siblings, unless two conditions are about the same thing. */
function flatten({ all, ...when }: PriceCondition): PriceCondition {
  const children = (all ?? []) as PriceCondition[];
  const names = [when, ...children].flatMap((child) => Object.keys(child));
  if (!all) return when;
  return new Set(names).size === names.length
    ? Object.assign({}, when, ...children)
    : { all, ...when };
}

const NAMED = {
  quality: "quality",
  resolution: "resolution",
  tier: "service_tier",
} as const;
const NAMED_TERMS = Object.keys(NAMED) as (keyof typeof NAMED)[];

export function readTerms(when: PriceCondition): Terms {
  const flat = flatten(when);
  const terms: Terms = { rest: {} };
  const [operator, tokens] = Object.entries(flat.context ?? {})[0] ?? [];
  if (operator === "gt" || operator === "gte")
    terms.context = { operator, tokens };
  for (const name of NAMED_TERMS) {
    const value = (flat[NAMED[name]] as Term | undefined)?.equals;
    if (typeof value === "string") terms[name] = value;
  }
  terms.hours = readHours(flat) ?? undefined;
  const isRead = (name: string) =>
    (name === "context" && terms.context) ||
    NAMED_TERMS.some((term) => NAMED[term] === name && terms[term]) ||
    (["all", "any", "utc_days"].includes(name) && terms.hours);
  terms.rest = Object.fromEntries(
    Object.entries(flat).filter(([name]) => !isRead(name)),
  );
  return terms;
}

export function writeTerms({
  context,
  hours,
  rest,
  ...named
}: Terms): PriceCondition {
  const when: PriceCondition = {};
  if (context) when.context = { [context.operator]: context.tokens };
  for (const name of NAMED_TERMS)
    if (named[name]) when[NAMED[name]] = { equals: named[name] };
  return { ...when, ...(hours && writeHours(hours)), ...rest };
}

/** The same time of day on the clock of the browser. */
export function localTime(utc: string): string {
  const [hours, minutes] = utc.split(":").map(Number);
  const date = new Date();
  date.setUTCHours(hours, minutes, 0, 0);
  return date.toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });
}

export function formatTokens(tokens: number): string {
  if (tokens >= 1e6 && tokens % 1e5 === 0) return `${tokens / 1e6}M`;
  return tokens >= 1000 && tokens % 100 === 0
    ? `${tokens / 1000}K`
    : tokens.toLocaleString();
}

function describeTerm(name: string, term: Term, t: TFunction): string {
  const [operator, operand] = Object.entries(term)[0] ?? [];
  const values = Array.isArray(operand) ? operand : [operand];
  const value = values.join(" / ");
  if (name === "context")
    return t(key(`context_${operator}`), {
      value: formatTokens(Number(operand)),
    });
  if (name === "date") return t(key(`date_${operator}`), { value });
  if (name === "service_tier") {
    const tier = value === "priority" ? "fast" : value;
    return t(key("tier"), {
      value: tier.charAt(0).toUpperCase() + tier.slice(1),
    });
  }
  if (name === "utc_days" && value === WEEKDAYS.replaceAll(",", " / "))
    return t(key("weekdays"));
  if (name === "utc_hours")
    return `UTC ${operator === "gte" ? "≥" : "<"} ${value}`;
  if (name === "holiday") return t(key("holidayCN"));
  if (["region", "search_context_size", "quality", "resolution"].includes(name))
    return t(key(name), { value });
  return `${name.replaceAll("_", " ")} = ${value}`;
}

function describeNot(inner: PriceCondition, t: TFunction): string {
  if ((inner.region as Term | undefined)?.equals === "global")
    return t(key("anyRegion"));
  return t(key("not"), { value: describeCondition(inner, t) });
}

export function describeCondition(
  condition: PriceCondition,
  t: TFunction,
): string {
  const when = flatten(condition);
  const hours = readHours({ all: when.all, any: when.any });
  const parts = hours ? [`${hours.from}–${hours.to} UTC`] : [];
  for (const [name, term] of Object.entries(when)) {
    if (name === "batch" || (name === "not" && "batch" in (term as Term)))
      continue;
    if (name === "all" || name === "any") {
      if (hours) continue;
      const children = (term as PriceCondition[]).map((child) =>
        describeCondition(child, t),
      );
      parts.push(children.join(name === "any" ? t(key("or")) : " · "));
    } else if (name === "not")
      parts.push(describeNot(term as PriceCondition, t));
    else parts.push(describeTerm(name, term as Term, t));
  }
  return parts.join(" · ");
}

/** The place of a price, such as `text.input.cache.read`. */
export function describePath(path: string, t: TFunction): string {
  const names = path.split(".").filter((name) => name && name !== "price");
  const at = names.indexOf("cache");
  const cache = at < 0 ? [] : names.splice(at);
  // Only the input is cached.
  if (cache.length > 1) names.pop();
  const labels = names.map((name) => t(key(`path_${name}`)));
  if (cache.length > 1) {
    const [kind, ttl] = cache.filter(
      (name) => name !== "cache" && name !== "explicit",
    );
    if (cache.includes("explicit")) labels.push(t(key("path_explicit")));
    if (kind)
      labels.push(
        [t(key(`path_cache_${kind}`)), ttl].filter(Boolean).join(" "),
      );
  }
  return labels.join(" · ");
}

export function describeFactor(factor: PriceFactor, t: TFunction): string {
  const leaves: [string, string][] = [];
  const walk = (node: PriceFactor, path: string) => {
    if (typeof node === "string") leaves.push([path, node]);
    else
      for (const [name, child] of Object.entries(node))
        walk(child, path ? `${path}.${name}` : name);
  };
  walk(factor, "");
  if (new Set(leaves.map(([, value]) => value)).size === 1)
    return `×${shortFactor(leaves[0][1])}`;
  return leaves
    .map(([path, value]) => `${describePath(path, t)} ×${shortFactor(value)}`)
    .join(", ");
}

const shortFactor = (value: string) =>
  value.length > 6 ? String(Number(Number(value).toFixed(4))) : value;
