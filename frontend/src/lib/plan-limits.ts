const NANO_PER_USD = 1_000_000_000n;
export const WINDOWS = [
  ["limit_5h_nano_usd", "5h"], ["limit_24h_nano_usd", "24h"],
  ["limit_7d_nano_usd", "7d"], ["limit_30d_nano_usd", "30d"],
] as const;

/** Exact decimal USD text without trailing fractional zeros (PLN-UI2). */
export function nanoToUsd(value: string | null): string {
  if (!value) return "";
  const nano = BigInt(value);
  const fraction = (nano % NANO_PER_USD).toString().padStart(9, "0").replace(/0+$/, "");
  return `${nano / NANO_PER_USD}${fraction ? `.${fraction}` : ""}`;
}
