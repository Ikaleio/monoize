import { useEffect, useMemo } from "react";
import { PLAYGROUND_GROUP_LOWEST_PRICE } from "@/components/playground/group-selector";
import { resolvePlaygroundKey } from "@/components/playground/auth";
import type { ComposerMode } from "@/components/playground/composer";
import type { PlaygroundPrefs } from "@/components/playground/prefs";
import { resolveUserPermittedGroups } from "@/lib/group-access";
import type { ApiKey, Group, User } from "@/lib/api";

export function usePlaygroundRouting({
  apiKeys,
  groups,
  user,
  mode,
  prefs,
  setPref,
}: {
  apiKeys: ApiKey[] | undefined;
  groups: Group[] | undefined;
  user: User | undefined;
  mode: ComposerMode;
  prefs: PlaygroundPrefs;
  setPref: <K extends keyof PlaygroundPrefs>(
    key: K,
    value: PlaygroundPrefs[K],
  ) => void;
}) {
  const selectableGroups = useMemo(
    () => (groups && user ? resolveUserPermittedGroups(user, groups) : []),
    [groups, user],
  );
  const selectableGroupIds = useMemo(
    () => selectableGroups.map((group) => group.id),
    [selectableGroups],
  );
  const modelForMode = mode === "image" ? prefs.imageModel : prefs.chatModel;
  const resolution = useMemo(
    () =>
      resolvePlaygroundKey(
        apiKeys,
        prefs.apiKeyId,
        prefs.group,
        selectableGroupIds,
        modelForMode.trim(),
      ),
    [apiKeys, prefs.apiKeyId, prefs.group, selectableGroupIds, modelForMode],
  );
  const chatResolution = useMemo(
    () =>
      mode === "chat"
        ? resolution
        : resolvePlaygroundKey(
            apiKeys,
            prefs.apiKeyId,
            prefs.group,
            selectableGroupIds,
            prefs.chatModel.trim(),
          ),
    [
      mode,
      resolution,
      apiKeys,
      prefs.apiKeyId,
      prefs.group,
      prefs.chatModel,
      selectableGroupIds,
    ],
  );
  const imageResolution = useMemo(
    () =>
      mode === "image"
        ? resolution
        : resolvePlaygroundKey(
            apiKeys,
            prefs.apiKeyId,
            prefs.group,
            selectableGroupIds,
            prefs.imageModel.trim(),
          ),
    [
      mode,
      resolution,
      apiKeys,
      prefs.apiKeyId,
      prefs.group,
      prefs.imageModel,
      selectableGroupIds,
    ],
  );

  useEffect(() => {
    if (!groups || !user || !prefs.group) return;
    if (prefs.group === PLAYGROUND_GROUP_LOWEST_PRICE) return;
    if (!selectableGroups.some((group) => group.id === prefs.group)) {
      setPref("group", "");
    }
  }, [groups, user, selectableGroups, prefs.group, setPref]);

  useEffect(() => {
    if (!apiKeys || !prefs.apiKeyId) return;
    if (resolution.reason === "key-unavailable") {
      setPref("apiKeyId", "");
    }
  }, [apiKeys, prefs.apiKeyId, resolution.reason, setPref]);

  const selectedGroupName = useMemo(
    () => groups?.find((group) => group.id === prefs.group)?.name,
    [groups, prefs.group],
  );

  return {
    selectableGroups,
    modelForMode,
    resolution,
    chatResolution,
    imageResolution,
    selectedGroupName,
  };
}
