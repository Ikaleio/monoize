import { format, subDays, subHours } from "date-fns";

export const RELATIVE_TIME_RANGES = ["1h", "24h", "7d", "30d"] as const;
export type RelativeTimeRange = (typeof RELATIVE_TIME_RANGES)[number];

/** `range` wins over `from`/`to`; the page recomputes `from` for a relative range. */
export interface TimeRangeValue {
  range?: RelativeTimeRange;
  from?: Date;
  to?: Date;
}

export function relativeRangeStart(range: RelativeTimeRange): Date {
  const now = new Date();
  switch (range) {
    case "1h":
      return subHours(now, 1);
    case "24h":
      return subHours(now, 24);
    case "7d":
      return subDays(now, 7);
    case "30d":
      return subDays(now, 30);
  }
}

const calendar = /^(\d{4})([-/])(\d\d)\2(\d\d)/;
const clock = /^(\d{1,2}):(\d\d)(?::(\d\d))?/;

// Interpret both ends in the browser's local time. Calendar days can have 23 or 25 hours.
export function parseLogTime(text: string, day = new Date()) {
  const date = calendar.exec(text);
  const length = date?.[0].length ?? 0;
  const separator = date && /^(?:\s+|T)/.exec(text.slice(length));
  const start = length + (separator?.[0].length ?? 0);
  const time = !date || separator ? clock.exec(text.slice(start)) : null;
  if (!date && !time) return;
  const y = date ? +date[1] : day.getFullYear(),
    m = date ? +date[3] - 1 : day.getMonth(),
    d = date ? +date[4] : day.getDate();
  const hh = Number(time?.[1] ?? 0),
    mm = Number(time?.[2] ?? 0),
    ss = Number(time?.[3] ?? 0);
  const value = new Date(y, m, d, hh, mm, ss);
  if (
    value.getFullYear() !== y ||
    value.getMonth() !== m ||
    value.getDate() !== d ||
    value.getHours() !== hh ||
    value.getMinutes() !== mm ||
    value.getSeconds() !== ss
  )
    return;
  const unit = time
    ? time[3]
      ? 1000
      : 60000
    : new Date(y, m, d + 1).getTime() - value.getTime();
  return {
    value,
    unit,
    dated: !!date,
    length: time ? start + time[0].length : length,
  };
}

/** The UI includes the last displayed second. The URL and SQL use an exclusive upper bound. */
export function formatLogWindow(start?: Date, end?: Date) {
  if (
    start &&
    end &&
    Number.isFinite(+start) &&
    Number.isFinite(+end) &&
    start.getMilliseconds() === 0 &&
    end.getMilliseconds() === 0
  ) {
    const last = new Date(+end - 1000);
    const day = format(start, "yyyy-MM-dd"),
      lastDay = format(last, "yyyy-MM-dd");
    if (
      format(start, "HH:mm:ss") === "00:00:00" &&
      format(last, "HH:mm:ss") === "23:59:59"
    )
      return day === lastDay ? day : day + ".." + lastDay;
    const precision =
      start.getSeconds() === 0 && last.getSeconds() === 59
        ? "HH:mm"
        : "HH:mm:ss";
    const a = format(start, precision),
      b = format(last, precision);
    return (
      day +
      " " +
      a +
      (day === lastDay && a === b
        ? ""
        : "-" + (day === lastDay ? "" : lastDay + " ") + b)
    );
  }
  return undefined;
}
