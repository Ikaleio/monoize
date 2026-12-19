import type { ApiKeyGroupRoutingMode, Group, User } from "@/lib/api";

type UserGroupSubject = Pick<
  User,
  "role" | "include_public_groups" | "group_ids"
> & {
  active_plan_group_ids?: string[];
};

/** Parse positive decimal multiplier string for lowest-cost sorting. */
function billingRatioValue(ratio: string): number {
  const parsed = Number.parseFloat(ratio);
  return Number.isFinite(parsed) ? parsed : Number.POSITIVE_INFINITY;
}

/**
 * Returns every group a user can route through in global `sort_order`.
 * Admins access all groups; standard users receive public groups (when enabled),
 * explicitly assigned private groups, and active subscription plan groups.
 */
export function resolveUserPermittedGroups(
  user: UserGroupSubject | null | undefined,
  groups: readonly Group[],
): Group[] {
  if (!user) return [];
  if (user.role === "admin" || user.role === "super_admin") {
    return [...groups];
  }
  const assigned = new Set(user.group_ids ?? []);
  const planGroups = new Set(user.active_plan_group_ids ?? []);
  return groups.filter(
    (group) =>
      (user.include_public_groups && group.user_selectable) ||
      assigned.has(group.id) ||
      planGroups.has(group.id),
  );
}

/** Order groups according to an API key's routing mode (`auto` vs `lowest_price`). */
export function sortGroupsForMode(
  groups: readonly Group[],
  mode: Exclude<ApiKeyGroupRoutingMode, "custom">,
): Group[] {
  if (mode === "auto") return [...groups];
  return [...groups].sort((left, right) => {
    const diff =
      billingRatioValue(left.billing_ratio) -
      billingRatioValue(right.billing_ratio);
    if (diff !== 0) return diff;
    return left.sort_order - right.sort_order;
  });
}

/**
 * Resolve the effective ordered group list for an API key given its owner's
 * current permissions. Custom lists are intersected with current permissions.
 */
export function resolveKeyEffectiveGroups(
  mode: ApiKeyGroupRoutingMode,
  customGroupIds: readonly string[],
  permittedGroups: readonly Group[],
): Group[] {
  if (mode === "auto" || mode === "lowest_price") {
    return sortGroupsForMode(permittedGroups, mode);
  }
  const permittedById = new Map(
    permittedGroups.map((group) => [group.id, group]),
  );
  const seen = new Set<string>();
  const resolved: Group[] = [];
  for (const id of customGroupIds) {
    if (seen.has(id)) continue;
    const match = permittedById.get(id);
    if (match) {
      seen.add(id);
      resolved.push(match);
    }
  }
  return resolved;
}

/** Stable cache key segment reflecting a user's current group access set. */
export function userGroupScopeKey(
  user: UserGroupSubject | null | undefined,
): string {
  if (!user) return "";
  return `${user.include_public_groups ? "pub" : "priv"}:${(user.group_ids ?? []).join(",")}`;
}
