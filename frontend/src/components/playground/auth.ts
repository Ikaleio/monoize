import type { ApiKey } from "@/lib/api";
import { PLAYGROUND_GROUP_LOWEST_PRICE } from "./group-selector";

export type KeyResolutionReason =
  | "internal"
  | "ok"
  | "key-unavailable"
  | "no-model-key"
  | "no-group-key";

export interface ResolvedPlaygroundKey {
  key: ApiKey | null;
  reason: KeyResolutionReason;
}

export function isEligibleKey(key: ApiKey, now = Date.now()): boolean {
  if (!key.enabled) return false;
  if (!key.expires_at) return true;
  const expires = Date.parse(key.expires_at);
  return Number.isNaN(expires) || expires > now;
}

function allowsModel(key: ApiKey, modelId: string): boolean {
  return (
    !modelId ||
    key.model_limits.length === 0 ||
    key.model_limits.includes(modelId)
  );
}

function coversGroup(
  key: ApiKey,
  groupId: string,
  permittedGroupIds: readonly string[],
): boolean {
  if (!groupId || groupId === PLAYGROUND_GROUP_LOWEST_PRICE) return true;
  const mode = key.group_routing_mode ?? "auto";
  if (mode === "auto" || mode === "lowest_price") {
    return permittedGroupIds.includes(groupId);
  }
  return key.group_ids.includes(groupId);
}

/**
 * Resolves only the explicitly selected key. An empty selection means the
 * built-in credential; an invalid key never falls back to another user key.
 */
export function resolvePlaygroundKey(
  keys: ApiKey[] | undefined,
  pinnedKeyId: string,
  groupId: string,
  permittedGroupIds: readonly string[],
  modelId: string,
): ResolvedPlaygroundKey {
  if (!pinnedKeyId) {
    return { key: null, reason: "internal" };
  }

  const key = (keys ?? []).find(
    (candidate) => candidate.id === pinnedKeyId && isEligibleKey(candidate),
  );
  if (!key) {
    return { key: null, reason: "key-unavailable" };
  }
  if (!coversGroup(key, groupId, permittedGroupIds)) {
    return { key: null, reason: "no-group-key" };
  }
  if (!allowsModel(key, modelId)) {
    return { key: null, reason: "no-model-key" };
  }
  return { key, reason: "ok" };
}
