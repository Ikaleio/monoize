import type { UsagePeriod } from "./api";

export const minute = 60_000;
export const day = 1440 * minute;
export const USAGE_WINDOWS = ["1h", "24h", "today", "7d", "30d"] as const;
export type UsageWindow = (typeof USAGE_WINDOWS)[number];
export type CustomWindow = { start: string; end: string };
const storageKey = "monoize-home-window";

export function readStoredUsageWindow(): UsageWindow {
  try {
    const stored = localStorage.getItem(storageKey);
    return USAGE_WINDOWS.find((option) => option === stored) ?? "24h";
  } catch {
    return "24h";
  }
}

export function storeUsageWindow(value: UsageWindow) {
  try {
    localStorage.setItem(storageKey, value);
  } catch {
    // Storage may be unavailable; the in-memory selection still applies.
  }
}

export function localDate(time: number) {
  const d = new Date(time);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

export function periodFor(range: UsageWindow | CustomWindow, now: number): UsagePeriod {
  let from: number,
    to = now;
  if (typeof range !== "string") {
    from = new Date(`${range.start}T00:00:00`).getTime();
    const last = new Date(`${range.end}T00:00:00`);
    last.setDate(last.getDate() + 1);
    to = Math.min(now, last.getTime());
  } else if (range === "today") {
    from = new Date(now).setHours(0, 0, 0, 0);
  } else {
    from = now - { "1h": 60 * minute, "24h": day, "7d": 7 * day, "30d": 30 * day }[range];
  }
  to = Math.max(to, from + 1);
  const length = to - from;
  const step =
    length <= 60 * minute
      ? minute
      : length <= day + 60 * minute
        ? 15 * minute
        : length <= 7 * day + 60 * minute
          ? 120 * minute
          : day;
  const previous =
    range === "today"
      ? Math.min(new Date(from).setDate(new Date(from).getDate() - 1), from - length)
      : from - length;
  return { from, to, step, previous };
}
