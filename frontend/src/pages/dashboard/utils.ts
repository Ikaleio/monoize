import type { PublicSystemSettings, UsageBucket, UsagePeriod } from "@/lib/api";
import { day, localDate, minute } from "@/lib/usage-window";
// Use the same ordered swatches as the composition charts for the leading series.
const palette = [1, 9, 2, 10, 6, 8, 3, 4, 5, 7, 11, 12, 13, 14, 15, 16].map((i) => `hsl(var(--chart-${i}))`);
export function seriesColors(rows: UsageBucket[], field: "model" | "key") {
  const costs = new Map<string, number>();
  for (const row of rows) {
    const id = row[field];
    costs.set(id, (costs.get(id) ?? 0) + row.fees.reduce((n, v) => n + Number(v), 0));
  }
  const ranked = Array.from(costs).sort(([a, x], [b, y]) => y - x || a.localeCompare(b));
  return new Map(ranked.map(([id], i) => [id, palette[i % palette.length]]));
}

/** DH-8b: the configured base URL, or the current origin when it is empty. */
export function resolveApiBase(settings: Pick<PublicSystemSettings, "api_base_url"> | undefined): {
  url: string;
  isFallback: boolean;
} {
  const configured = settings?.api_base_url?.trim() ?? "";
  return configured ? { url: configured, isFallback: false } : { url: window.location.origin, isFallback: true };
}

/** Compact SI-style token counts (e.g. 10M, 1.2B). */
export function short(value: number): string {
  if (!Number.isFinite(value) || value === 0) return "0";
  const abs = Math.abs(value);
  const sign = value < 0 ? "-" : "";
  const format = (n: number, suffix: string) => {
    const rounded = Math.round(n * 10) / 10;
    const text = Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(1);
    return `${sign}${text}${suffix}`;
  };
  if (abs >= 1e12) return format(abs / 1e12, "T");
  if (abs >= 1e9) return format(abs / 1e9, "B");
  if (abs >= 1e6) return format(abs / 1e6, "M");
  if (abs >= 1e3) return format(abs / 1e3, "K");
  return `${sign}${Math.round(abs).toLocaleString("en-US")}`;
}

export type Period = UsagePeriod & { boundaries: number[] };
export const neutral = "hsl(var(--muted-foreground))";
export const swatches = palette.slice(0, 5);
export const sum = (a: number[]) => a.reduce((s, v) => s + v, 0);
export const num = (v: number) => Math.round(v).toLocaleString();
const amounts = new Map<number, Intl.NumberFormat>();
export function usd(v: number, d = 2) {
  let formatter = amounts.get(d);
  if (!formatter) {
    formatter = new Intl.NumberFormat("en-US", { minimumFractionDigits: d, maximumFractionDigits: d });
    amounts.set(d, formatter);
  }
  return (v < 0 ? "−$" : "$") + formatter.format(Math.abs(v));
}
export const pct = (v: number, d = 1) => (v * 100).toFixed(d) + "%";
export function change(a: number, b: number, points = false) {
  if (!Number.isFinite(a) || !Number.isFinite(b) || (!b && !points)) return "—";
  const d = Number(((points ? a - b : a / b - 1) * 100).toFixed(points ? 2 : 1));
  return (d > 0 ? "+" : d < 0 ? "−" : "") + Math.abs(d).toFixed(points ? 2 : 1) + (points ? " pp" : "%");
}
export const clock = (ms: number) => new Date(ms).toTimeString().slice(0, 5);
export const stamp = (ms: number) => localDate(ms).slice(5).replace("-", "/") + " " + clock(ms);
export function label(p: Period, i: number, full = false) {
  const t = p.boundaries[i],
    end = p.boundaries[i + 1];
  if (!full)
    return p.step === day || (p.step > 60 * minute && clock(t) === "00:00") ? stamp(t).slice(0, 5) : clock(t);
  return stamp(t) + " – " + (localDate(t) === localDate(end) ? clock(end) : stamp(end));
}

/** Use local clock multiples, not rounded fractions of the available samples. */
export function timeTicks(p: Period, slots: number) {
  const minutes = (p.to - p.from) / minute / Math.max(1, slots - 1);
  const interval =
    [1, 2, 5, 10, 15, 20, 30, 60, 120, 180, 240, 360, 480, 720, 1440, 2880, 4320, 7200, 10080, 20160, 43200].find(
      (n) => n >= minutes && n % (p.step / minute) === 0,
    ) ?? 43200;
  const ticks: number[] = [];
  let midnight = 0;
  for (let i = 0; i < p.boundaries.length - 1; i++) {
    const date = new Date(p.boundaries[i]);
    if (date.getSeconds() || date.getMilliseconds()) continue;
    const local = date.getHours() * 60 + date.getMinutes();
    if (interval < 1440 ? local % interval === 0 : local === 0 && midnight++ % (interval / 1440) === 0)
      ticks.push(i);
  }
  return ticks.length ? ticks : [0];
}
export interface Stats {
  calls: number;
  errors: number;
  input: number;
  output: number;
  tokens: number;
  rate: number;
  cache: number;
  usage: number[];
  fees: number[];
  cost: number;
  nano: bigint;
}
export function stats(rows: UsageBucket[]): Stats {
  const costs = [0n, 0n, 0n, 0n, 0n];
  let calls = 0,
    errors = 0,
    input = 0,
    output = 0,
    read = 0,
    write = 0;
  for (const row of rows) {
    calls += row.calls;
    errors += row.errors;
    input += row.input;
    output += row.output;
    read += row.read;
    write += row.write;
    for (let i = 0; i < costs.length; i++) costs[i] += BigInt(row.fees[i]);
  }
  const nano = costs.reduce((a, b) => a + b, 0n);
  return {
    calls,
    errors,
    input,
    output,
    tokens: input + output,
    rate: 1 - errors / calls,
    cache: read / input,
    usage: [read, input - read - write, write, output],
    fees: costs.map((v) => Number(v) / 1e9),
    cost: Number(nano) / 1e9,
    nano,
  };
}
export function group(rows: UsageBucket[], key: "key" | "model" | "all") {
  const groups = new Map<string, UsageBucket[]>();
  for (const row of rows) {
    const id = key === "all" ? "" : row[key];
    const existing = groups.get(id);
    if (existing) existing.push(row);
    else groups.set(id, [row]);
  }
  return groups;
}
export function buckets(rows: UsageBucket[], p: Period) {
  const buckets = Array.from({ length: p.boundaries.length - 1 }, () => [] as UsageBucket[]);
  for (const row of rows) buckets[row.bucket].push(row);
  return buckets.map(stats);
}

/** Table sparklines need only cost, not a full token breakdown for every empty interval. */
export function costHistory(rows: UsageBucket[], p: Period) {
  const values = Array<number>(p.boundaries.length - 1).fill(0);
  for (const row of rows) for (const fee of row.fees) values[row.bucket] += Number(fee);
  return values;
}
