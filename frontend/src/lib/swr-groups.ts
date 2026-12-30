import { mutate } from "swr";
import {
  api,
  type CreateGroupInput,
  type Group,
  type UpdateGroupInput,
} from "./api";
import { SWR_KEYS } from "./swr";

function sortGroups(groups: Group[]): Group[] {
  return [...groups].sort(
    (a, b) =>
      a.sort_order - b.sort_order ||
      a.created_at.localeCompare(b.created_at) ||
      a.id.localeCompare(b.id),
  );
}

export async function createGroupOptimistic(
  input: CreateGroupInput,
  currentGroups: Group[],
  onError?: (error: Error) => void,
) {
  const now = new Date().toISOString();
  const tempGroup: Group = {
    id: `temp-${Date.now()}`,
    name: input.name.trim(),
    description: (input.description ?? "").trim(),
    user_selectable: input.user_selectable ?? false,
    sort_order:
      input.sort_order ??
      currentGroups.reduce(
        (max, group) => Math.max(max, group.sort_order),
        -1,
      ) + 1,
    auto_position: input.add_to_auto ? Number.MAX_SAFE_INTEGER : null,
    billing_ratio: input.billing_ratio ?? "1",
    authorized_user_ids: input.authorized_user_ids ?? [],
    created_at: now,
    updated_at: now,
  };
  mutate(
    SWR_KEYS.DASHBOARD_GROUPS,
    sortGroups([...currentGroups, tempGroup]),
    false,
  );

  try {
    const created = await api.createGroup(input);
    mutate(SWR_KEYS.DASHBOARD_GROUPS);
    if (input.authorized_user_ids !== undefined) mutate(SWR_KEYS.USERS);
    return created;
  } catch (error) {
    mutate(SWR_KEYS.DASHBOARD_GROUPS, currentGroups, false);
    if (onError && error instanceof Error) {
      onError(error);
    }
    throw error;
  }
}

export async function updateGroupOptimistic(
  groupId: string,
  input: UpdateGroupInput,
  currentGroups: Group[],
  onError?: (error: Error) => void,
) {
  const optimistic = sortGroups(
    currentGroups.map((g) =>
      g.id === groupId
        ? {
            ...g,
            name: input.name ?? g.name,
            description: input.description ?? g.description,
            user_selectable: input.user_selectable ?? g.user_selectable,
            sort_order: input.sort_order ?? g.sort_order,
            billing_ratio: input.billing_ratio ?? g.billing_ratio,
            authorized_user_ids:
              input.authorized_user_ids ?? g.authorized_user_ids,
            updated_at: new Date().toISOString(),
          }
        : g,
    ),
  );
  mutate(SWR_KEYS.DASHBOARD_GROUPS, optimistic, false);

  try {
    const updated = await api.updateGroup(groupId, input);
    mutate(SWR_KEYS.DASHBOARD_GROUPS);
    if (input.authorized_user_ids !== undefined) {
      mutate(SWR_KEYS.USERS);
      mutate(SWR_KEYS.ME);
    }
    return updated;
  } catch (error) {
    mutate(SWR_KEYS.DASHBOARD_GROUPS, currentGroups, false);
    if (onError && error instanceof Error) {
      onError(error);
    }
    throw error;
  }
}

export async function reorderGroupsOptimistic(
  groupIds: string[],
  currentGroups: Group[],
  onError?: (error: Error) => void,
) {
  const groupsById = new Map(currentGroups.map((group) => [group.id, group]));
  const updatedAt = new Date().toISOString();
  const optimistic = groupIds.flatMap((groupId, sortOrder) => {
    const group = groupsById.get(groupId);
    return group
      ? [{ ...group, sort_order: sortOrder, updated_at: updatedAt }]
      : [];
  });
  mutate(SWR_KEYS.DASHBOARD_GROUPS, optimistic, false);

  try {
    await api.reorderGroups(groupIds);
    mutate(SWR_KEYS.DASHBOARD_GROUPS);
  } catch (error) {
    mutate(SWR_KEYS.DASHBOARD_GROUPS, currentGroups, false);
    if (onError && error instanceof Error) {
      onError(error);
    }
    throw error;
  }
}

export async function setAutoGroupsOptimistic(
  groupIds: string[],
  currentGroups: Group[],
) {
  const positions = new Map(groupIds.map((id, position) => [id, position]));
  await mutate(
    SWR_KEYS.DASHBOARD_GROUPS,
    async () => {
      await api.setAutoGroups(groupIds);
      return undefined;
    },
    {
      optimisticData: currentGroups.map((group) => ({
        ...group,
        auto_position: positions.get(group.id) ?? null,
      })),
      populateCache: false,
      rollbackOnError: true,
    },
  );
}

export async function deleteGroupOptimistic(
  groupId: string,
  currentGroups: Group[],
  onError?: (error: Error) => void,
) {
  mutate(
    SWR_KEYS.DASHBOARD_GROUPS,
    currentGroups.filter((g) => g.id !== groupId),
    false,
  );

  try {
    await api.deleteGroup(groupId);
    mutate(SWR_KEYS.DASHBOARD_GROUPS);
    mutate(SWR_KEYS.USERS);
    mutate(SWR_KEYS.API_KEYS);
    mutate(SWR_KEYS.PROVIDERS);
    mutate(SWR_KEYS.BILLING_PLANS);
    mutate(SWR_KEYS.ME);
  } catch (error) {
    mutate(SWR_KEYS.DASHBOARD_GROUPS, currentGroups, false);
    if (onError && error instanceof Error) {
      onError(error);
    }
    throw error;
  }
}
