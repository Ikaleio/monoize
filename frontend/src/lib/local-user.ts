import type { User } from "./api";

/** Whoever uses this computer. Without accounts there is nobody else, and nothing to forbid. */
export const LOCAL_USER: User = {
  id: "local",
  username: "",
  role: "super_admin",
  created_at: "",
  enabled: true,
  two_factor_enabled: false,
  email_verified: false,
  balance_nano_usd: "0",
  balance_usd: "0",
  balance_unlimited: true,
  include_public_groups: true,
  group_ids: [],
};
