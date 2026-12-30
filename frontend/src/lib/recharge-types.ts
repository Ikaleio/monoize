// Recharge system (recharge-system.spec.md §9)

/** RC-A1 user-facing channel object; never contains config_json. */
export interface RechargeChannel {
  sandbox?: boolean;
  id: string;
  name: string;
  type_id: string;
  currency: string;
  usd_rate: string;
  min_credit_usd: string;
  max_credit_usd: string;
  pay_scale: number;
}

export type RechargeOrderStatus =
  | "pending"
  | "succeeded"
  | "failed"
  | "expired"
  | "refund_pending"
  | "refund_failed"
  | "refunded";

/** RC-A3 order object; `username` present only for admin callers. */
export interface RechargeOrder {
  id: string;
  user_id: string;
  username?: string | null;
  payment_channel_id: string;
  channel_type_id: string;
  channel_name: string;
  status: RechargeOrderStatus;
  credit_nano_usd: string;
  credit_usd: string;
  pay_currency: string;
  pay_amount: string;
  usd_rate: string;
  provider_order_id: string | null;
  error_code: string | null;
  paid_at: string | null;
  expires_at: string;
  created_at: string;
}

export interface RechargeOrdersResponse {
  orders: RechargeOrder[];
  total: number;
}

export interface CreateRechargeOrderInput {
  payment_channel_id: string;
  credit_nano_usd?: string;
  credit_usd?: string;
}

export interface CreateRechargeOrderResponse {
  order: RechargeOrder;
  payment: { kind: "redirect"; url: string };
}

export interface RechargeOrdersFilter {
  status?: RechargeOrderStatus;
  username?: string;
}

/** RC-A5 ledger entry; `username` present only for admin callers. */
export interface LedgerEntry {
  id: string;
  user_id: string;
  username?: string | null;
  kind: string;
  delta_nano_usd: string;
  delta_usd: string;
  balance_after_nano_usd: string | null;
  meta_json: Record<string, unknown>;
  created_at: string;
}

export interface LedgerResponse {
  entries: LedgerEntry[];
  total: number;
}

/** §9.2 admin channel object; secret config fields are masked to "". */
export interface PaymentChannel {
  webhook_configured?: boolean;
  id: string;
  name: string;
  type_id: string;
  enabled: boolean;
  currency: string;
  usd_rate: string;
  min_credit_usd: string;
  max_credit_usd: string;
  config: Record<string, string>;
  sort_order: number;
  created_at: string;
  updated_at: string;
}

export interface CreatePaymentChannelInput {
  name: string;
  type_id: string;
  currency: string;
  usd_rate: string;
  min_credit_usd?: string;
  max_credit_usd?: string;
  enabled?: boolean;
  sort_order?: number;
  config: Record<string, string>;
}

export interface UpdatePaymentChannelInput {
  name?: string;
  usd_rate?: string;
  min_credit_usd?: string;
  max_credit_usd?: string;
  enabled?: boolean;
  sort_order?: number;
  config?: Record<string, string>;
}
