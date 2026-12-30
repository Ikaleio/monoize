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

/** The list that automatic routing tries, in its order. */
export function automaticGroups(groups: readonly Group[]): Group[] {
  return groups
    .filter((group) => group.auto_position !== null)
    .sort((left, right) => left.auto_position! - right.auto_position!);
}

/**
 * Returns every group a user can route through: those of the automatic list in
 * its order, then the others in global `sort_order`.
 * Admins access all groups; standard users receive public groups (when enabled),
 * explicitly assigned private groups, and active subscription plan groups.
 */
export function resolveUserPermittedGroups(
  user: UserGroupSubject | null | undefined,
  groups: readonly Group[],
): Group[] {
  if (!user) return [];
  const ordered = [
    ...automaticGroups(groups),
    ...groups.filter((group) => group.auto_position === null),
  ];
  if (user.role === "admin" || user.role === "super_admin") return ordered;
  const assigned = new Set(user.group_ids ?? []);
  const planGroups = new Set(user.active_plan_group_ids ?? []);
  return ordered.filter(
    (group) =>
      (user.include_public_groups && group.user_selectable) ||
      assigned.has(group.id) ||
      planGroups.has(group.id),
  );
}

/** The groups that an automatic routing mode tries, in order. */
export function sortGroupsForMode(
  groups: readonly Group[],
  mode: Exclude<ApiKeyGroupRoutingMode, "custom">,
): Group[] {
  const automatic = automaticGroups(groups);
  if (mode === "auto") return automatic;
  // A stable sort: equal multipliers keep the order of the automatic list.
  return automatic.sort(
    (left, right) =>
      billingRatioValue(left.billing_ratio) -
      billingRatioValue(right.billing_ratio),
  );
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
