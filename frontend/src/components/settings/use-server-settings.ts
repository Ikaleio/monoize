import { useState } from "react";
import { useTranslation } from "react-i18next";
import useSWR from "swr";

import * as features from "@/features";
import { api, DashboardApiError } from "@/lib/api";
import { apiErrorMessage } from "@/lib/api-error";
import type { RuntimeSettings, RuntimeValue } from "@/lib/runtime-settings";
import {
  diffServerSettings,
  isServerValueInvalid,
  serverRisks,
  type ServerChanges,
} from "./server-values";
import type { HighRiskChange, SettingChange } from "./settings-diff";

/** Unsaved edits of the settings of one server node. */
export interface ServerDraft {
  /** `undefined` until the first load succeeds. */
  data: RuntimeSettings | undefined;
  failed: boolean;
  retrying: boolean;
  retry: () => unknown;
  changes: ServerChanges;
  /** The changes as the save bar lists them, and those to confirm first. */
  changeList: SettingChange[];
  risks: HighRiskChange[];
  dirty: boolean;
  saving: boolean;
  invalidIds: string[];
  /** Why the draft cannot be saved, or why the last attempt failed. */
  blockedReason: string | null;
  error: string | null;
  update: (id: string, value: RuntimeValue) => void;
  discard: () => void;
  /** Resolves to false when the server refused the changes; the draft is then kept. */
  save: () => Promise<boolean>;
}

/** `node` is a node name, or empty for the node that serves this dashboard. */
function useNodeDraft(node: string): ServerDraft {
  const { t } = useTranslation();
  const [changes, setChanges] = useState<ServerChanges>({});
  // The settings that the draft started from. The server rejects a save when its
  // revision has moved on, so a refetch must not replace them under the draft.
  const [base, setBase] = useState<RuntimeSettings | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const {
    data: remote,
    error: loadError,
    isValidating,
    mutate,
  } = useSWR(["runtime-settings", node], () => api.getRuntimeSettings(node));

  const data = base ?? remote;
  const dirty = Object.keys(changes).length > 0;
  const invalidIds = data
    ? Object.keys(changes).filter((id) =>
        isServerValueInvalid(data, id, changes[id]),
      )
    : [];
  const stale = !saving && base !== null && remote?.revision !== base.revision;

  const reset = () => {
    setChanges({});
    setBase(null);
    setError(null);
  };

  const update = (id: string, value: RuntimeValue) => {
    if (!data) return;
    const next = { ...changes, [id]: value };
    const unchanged = data.secrets.includes(id)
      ? value === "" || (value === null && !data.configured.includes(id))
      : value === data.values[id];
    if (unchanged) delete next[id];
    setBase(Object.keys(next).length > 0 ? data : null);
    setChanges(next);
    setError(null);
  };

  const save = async () => {
    if (!data || !dirty) return true;
    setSaving(true);
    const visible = Object.fromEntries(
      Object.entries(changes).filter(([id]) => !data.secrets.includes(id)),
    );
    try {
      await mutate(api.updateRuntimeSettings(data, changes), {
        optimisticData: { ...data, values: { ...data.values, ...visible } },
        rollbackOnError: true,
        revalidate: false,
      });
      reset();
      return true;
    } catch (reason) {
      // Limits that depend on each other are only checked by the server, and only its
      // message names them.
      const conflict =
        reason instanceof DashboardApiError &&
        reason.code === "invalid_runtime_setting";
      setError(conflict ? reason.message : apiErrorMessage(reason, t));
      return false;
    } finally {
      setSaving(false);
    }
  };

  return {
    data,
    failed: loadError !== undefined,
    retrying: isValidating,
    retry: () => mutate(),
    changes,
    changeList: data ? diffServerSettings(data, changes, t) : [],
    risks: serverRisks(changes, t),
    dirty,
    saving,
    invalidIds,
    blockedReason: stale
      ? t("runtime.stale")
      : invalidIds.length > 0
        ? t("settings.saveBlockedInvalid")
        : null,
    error,
    update,
    discard: () => {
      reset();
      if (stale) void mutate();
    },
    save,
  };
}

const EMPTY_DRAFT: ServerDraft = {
  data: undefined,
  failed: false,
  retrying: false,
  retry: () => {},
  changes: {},
  changeList: [],
  risks: [],
  dirty: false,
  saving: false,
  invalidIds: [],
  blockedReason: null,
  error: null,
  update: () => {},
  discard: () => {},
  save: async () => true,
};

export const useServerDraft: (node: string) => ServerDraft =
  features.serverSettings ? useNodeDraft : () => EMPTY_DRAFT;

/** The node that serves this dashboard, plus the node picked in the server section. */
export function useServerSettings() {
  const [node, setNode] = useState("");
  const local = useServerDraft("");
  const other = useServerDraft(node);
  const drafts = node ? [local, other] : [local];

  return {
    local,
    selected: node ? other : local,
    drafts,
    dirty: drafts.some((draft) => draft.dirty),
    invalidIds: drafts.flatMap((draft) => draft.invalidIds),
    blockedReason:
      drafts.find((draft) => draft.blockedReason)?.blockedReason ?? null,
    error: drafts.find((draft) => draft.error)?.error ?? null,
    selectNode: (id: string) => setNode(id === local.data?.local ? "" : id),
    discard: () => drafts.forEach((draft) => draft.discard()),
    save: async () => {
      for (const draft of drafts) if (!(await draft.save())) return false;
      return true;
    },
  };
}
