import type { TFunction } from "i18next";

export const SECONDS_PER_DAY = 86400;
const SECONDS_PER_HOUR = 3600;
const SECONDS_PER_MINUTE = 60;

/** Exact plan duration in the largest unit that divides it; never rounds. */
export function formatPlanDuration(seconds: number, t: TFunction): string {
  if (seconds % SECONDS_PER_DAY === 0) {
    return t("wallet.duration.days", { count: seconds / SECONDS_PER_DAY });
  }
  if (seconds % SECONDS_PER_HOUR === 0) {
    return t("wallet.duration.hours", { count: seconds / SECONDS_PER_HOUR });
  }
  if (seconds % SECONDS_PER_MINUTE === 0) {
    return t("wallet.duration.minutes", {
      count: seconds / SECONDS_PER_MINUTE,
    });
  }
  return t("wallet.duration.seconds", { count: seconds });
}
