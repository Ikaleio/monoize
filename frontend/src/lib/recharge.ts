import type {
  RechargeOrder,
  RechargeOrdersResponse,
  RechargeOrderStatus,
} from "./api";

// Exact BigInt arithmetic for the recharge flow (recharge-system.spec.md
// RC-U2/RC-U6): no amount or rate passes through IEEE floats.

const NANO_PER_USD = 1_000_000_000n;

/** Parse a positive USD decimal string into nano-USD; null when invalid. */
export function parseUsdToNano(usd: string): bigint | null {
  const trimmed = usd.trim();
  if (!/^\d+(?:\.\d*)?$/.test(trimmed)) return null;
  const [wholeRaw, fracRaw = ""] = trimmed.split(".");
  if (fracRaw.length > 9) return null;
  const value =
    BigInt(wholeRaw) * NANO_PER_USD + BigInt(fracRaw.padEnd(9, "0") || "0");
  return value > 0n ? value : null;
}

interface ParsedRate {
  mantissa: bigint;
  scale: number;
}

/** Parse an RC-U5 `usd_rate` decimal string; null when invalid. */
function parseRate(rate: string): ParsedRate | null {
  const match = /^(\d{1,12})(?:\.(\d{1,9}))?$/.exec(rate.trim());
  if (!match) return null;
  const frac = match[2] ?? "";
  const mantissa = BigInt(match[1] + frac);
  if (mantissa <= 0n) return null;
  return { mantissa, scale: frac.length };
}

/**
 * RC-U6: pay_amount = ceil_to_scale(credit_usd * usd_rate, payScale),
 * returned as minor units (integer count of 10^-payScale currency units).
 */
export function payMinorUnits(
  creditNanoUsd: bigint,
  usdRate: string,
  payScale: number,
): bigint | null {
  if (creditNanoUsd <= 0n || payScale < 0 || payScale > 9) return null;
  const rate = parseRate(usdRate);
  if (!rate) return null;
  const divisor = 10n ** BigInt(9 + rate.scale - payScale);
  const product = creditNanoUsd * rate.mantissa;
  const ceil =
    product % divisor === 0n ? product / divisor : product / divisor + 1n;
  return ceil > 0n ? ceil : 1n;
}

/** Render minor units as an RC-U4 decimal string with exactly `scale` digits. */
export function formatMinorUnits(units: bigint, scale: number): string {
  if (scale === 0) return units.toString();
  const divisor = 10n ** BigInt(scale);
  const whole = units / divisor;
  const frac = (units % divisor).toString().padStart(scale, "0");
  return `${whole}.${frac}`;
}

/** Convenience: full RC-U6 preview from a USD input string; null when invalid. */
export function previewPayAmount(
  creditUsd: string,
  usdRate: string,
  payScale: number,
): string | null {
  const nano = parseUsdToNano(creditUsd);
  if (nano === null) return null;
  const units = payMinorUnits(nano, usdRate, payScale);
  return units === null ? null : formatMinorUnits(units, payScale);
}

/** Payment channel capability matrix, keyed by adapter `type_id`. */
export const SUPPORTS_REFUND: Record<string, boolean> = {
  alipay: true,
  epay: false,
  epay_v2: true,
  stripe: true,
};

interface ConfigField {
  key: string;
  secret: boolean;
  optional?: boolean;
}

/** RC-P5 config schemas, keyed by adapter `type_id`. */
export const CONFIG_FIELDS: Record<string, ConfigField[]> = {
  epay: [
    { key: "gateway_url", secret: false },
    { key: "merchant_id", secret: false },
    { key: "merchant_key", secret: true },
    { key: "pay_type", secret: false, optional: true },
  ],
  epay_v2: [
    { key: "gateway_url", secret: false },
    { key: "merchant_id", secret: false },
    { key: "merchant_private_key", secret: true },
    { key: "platform_public_key", secret: false },
    { key: "pay_type", secret: false, optional: true },
  ],
  alipay: [
    { key: "app_id", secret: false },
    { key: "seller_id", secret: false },
    { key: "merchant_private_key", secret: true },
    { key: "platform_public_key", secret: false },
  ],
  stripe: [
    { key: "secret_key", secret: true },
    { key: "webhook_secret", secret: true },
  ],
};

export const PAYMENT_TYPE_IDS = Object.keys(CONFIG_FIELDS);

/** RC-W5: default wallet-ledger kinds — every non-per-request kind. */
export const WALLET_LEDGER_KINDS = [
  "recharge",
  "recharge_refund",
  "recharge_refund_hold",
  "recharge_refund_release",
  "admin_adjustment",
  "invite",
  "redemption",
  "plan_purchase",
  "sub_account_transfer_out",
  "sub_account_transfer_in",
  "sub_account_refund",
  "sub_account_debt_transfer",
  "sub_account_delete_settlement",
  "admin_sub_account_adjustment",
] as const;

export const ORDER_STATUSES: RechargeOrderStatus[] = [
  "pending",
  "succeeded",
  "failed",
  "expired",
  "refund_pending",
  "refund_failed",
  "refunded",
];

export type StatusVariant = "success" | "warning" | "info" | "destructive";

export const ORDER_STATUS_VARIANTS: Record<RechargeOrderStatus, StatusVariant> =
  {
    pending: "info",
    succeeded: "success",
    failed: "destructive",
    expired: "warning",
    refund_pending: "info",
    refund_failed: "destructive",
    refunded: "warning",
  };

/** Late payment notifications can settle recently expired orders. */
export function awaitingPayment(order: RechargeOrder) {
  return (
    order.status === "pending" ||
    order.status === "refund_pending" ||
    (order.status === "expired" &&
      Date.now() < Date.parse(order.expires_at) + 15 * 60_000)
  );
}

/** Only poll pages with unsettled orders. */
export function orderRefreshInterval(page?: RechargeOrdersResponse) {
  return page?.orders.some(awaitingPayment) ? 5000 : 0;
}
