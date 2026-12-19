export interface BillingPlanPrice {
  id: string;
  price_nano_usd: string;
  price_usd: string;
  duration_seconds: number;
  created_at: string;
}

export interface BillingPlanPriceInput {
  price_nano_usd?: string;
  price_usd?: string;
  duration_seconds: number;
}

export interface BillingPlan {
  id: string;
  name: string;
  description: string;
  limit_5h_nano_usd: string | null;
  limit_24h_nano_usd: string | null;
  limit_7d_nano_usd: string | null;
  limit_30d_nano_usd: string | null;
  group_ids: string[];
  model_limits: string[];
  listed: boolean;
  prices: BillingPlanPrice[];
  created_at: string;
  updated_at: string;
}

export interface BillingPlanInput {
  name: string;
  description: string;
  limit_5h_nano_usd: string | null;
  limit_24h_nano_usd: string | null;
  limit_7d_nano_usd: string | null;
  limit_30d_nano_usd: string | null;
  group_ids: string[];
  model_limits: string[];
  listed: boolean;
  prices: BillingPlanPriceInput[];
}

export interface BillingPlanWindowUsage {
  limit_nano_usd: string;
  used_nano_usd: string;
  remaining_nano_usd: string;
  next_reset_at: string | null;
}

export interface BillingPlanSubscription {
  id: string;
  user_id: string;
  plan_id: string;
  price_id: string | null;
  plan_name: string;
  plan_description: string;
  group_ids: string[];
  model_limits: string[];
  price_nano_usd: string | null;
  starts_at: string;
  expires_at: string;
  windows: {
    five_hour: BillingPlanWindowUsage | null;
    twenty_four_hour: BillingPlanWindowUsage | null;
    seven_day: BillingPlanWindowUsage | null;
    thirty_day: BillingPlanWindowUsage | null;
  };
}
