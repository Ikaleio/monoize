import type { Notices } from "./runtime-settings";

export interface User extends Notices {
  id: string;
  two_factor_enabled: boolean;
  username: string;
  role: "super_admin" | "admin" | "user";
  created_at: string;
  last_login_at?: string;
  enabled: boolean;
  balance_nano_usd: string;
  balance_usd: string;
  balance_unlimited: boolean;
  email?: string | null;
  email_verified: boolean;
  /** When true, the user automatically inherits every public group. */
  include_public_groups: boolean;
  /** Private groups explicitly granted to this user. */
  group_ids: string[];
  /** Groups granted by the user's currently active billing plan, if any. */
  active_plan_group_ids?: string[];
  today_calls?: number;
  today_cost_nano_usd?: string;
  today_cost_usd?: string;
  active_plan_name?: string;
  active_plan_expires_at?: string;
}

export interface Passkey {
  id: string;
  name: string;
  rp_id: string;
}

export interface UpdateUserInput {
  disable_two_factor?: boolean;
  username?: string;
  password?: string;
  role?: User["role"];
  enabled?: boolean;
  balance_nano_usd?: string;
  balance_usd?: string;
  /** Signed delta applied to the locked balance (A6). */
  balance_delta_nano_usd?: string;
  /** Compare-and-set guard for `balance_nano_usd` (A7). */
  expected_balance_nano_usd?: string;
  /** User-visible ledger note (A8). */
  balance_note?: string;
  balance_unlimited?: boolean;
  email?: string | null;
  email_verified?: boolean;
  include_public_groups?: boolean;
  group_ids?: string[];
}
