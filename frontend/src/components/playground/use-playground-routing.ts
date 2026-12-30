import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import useSWR from "swr";
import { useAuth } from "@/hooks/use-auth";
import {
  useApiKeys,
  useDashboardGroups,
  useMarketplaceModels,
  useProviders,
} from "@/lib/swr";
import { resolveUserPermittedGroups } from "@/lib/group-access";
import type { ApiKey, Group } from "@/lib/api";
import type { ModelTarget } from "./prefs";
import {
  isEligibleKey,
  listPlaygroundModels,
  playgroundAuth,
  type PlaygroundAuth,
} from "./auth";
import type { PlaygroundSession, SourceTab } from "./session";

export interface SourceOption {
  value: string;
  tab: SourceTab;
  section: string;
  label: string;
  detail?: string;
  group?: Group;
  disabledChannel?: boolean;
}

export interface PlaygroundModel extends ModelTarget {
  vendor?: string;
}

function useEligibleKeys(keys?: ApiKey[]) {
  const [now, setNow] = useState(Date.now);
  const eligible = useMemo(
    () => (keys ?? []).filter((key) => isEligibleKey(key, now)),
    [keys, now],
  );
  useEffect(() => {
    let next = Infinity;
    for (const key of eligible) {
      if (key.expires_at) next = Math.min(next, Date.parse(key.expires_at));
    }
    if (!Number.isFinite(next)) return;
    const delay = Math.max(0, Math.min(next - Date.now(), 2_147_483_647));
    const timer = setTimeout(() => setNow(Date.now()), delay);
    return () => clearTimeout(timer);
  }, [eligible]);
  return eligible;
}

function useSources(source: string) {
  const { t } = useTranslation();
  const { user } = useAuth();
  const isAdmin = user?.role === "admin" || user?.role === "super_admin";
  const groups = useDashboardGroups(true, { dedupingInterval: 0 });
  const keys = useApiKeys({ dedupingInterval: 0 });
  const providers = useProviders({ dedupingInterval: 0 }, isAdmin);
  const eligible = useEligibleKeys(keys.data);
  const options = useMemo(() => {
    const account = t(isAdmin ? "playground.groups" : "playground.account");
    const items: SourceOption[] = [
      {
        section: account,
        tab: "groups",
        value: "auto",
        label: t("playground.groupAuto"),
        detail: t("playground.groupAutoHelp"),
      },
      {
        section: account,
        tab: "groups",
        value: "lowest",
        label: t("playground.groupLowestCost"),
        detail: t("playground.groupLowestCostHelp"),
      },
    ];
    for (const group of resolveUserPermittedGroups(user, groups.data ?? [])) {
      items.push({
        section: account,
        tab: "groups",
        value: `group:${group.id}`,
        label: group.name,
        detail: group.description,
        group,
      });
    }
    for (const key of eligible) {
      items.push({
        section: t("playground.keys"),
        tab: "keys",
        value: `key:${key.id}`,
        label: key.name,
        detail: `${key.key_prefix}…`,
      });
    }
    if (isAdmin && providers.data) {
      for (const provider of providers.data) {
        for (const channel of provider.channels) {
          items.push({
            section: t("playground.channels"),
            tab: "channels",
            value: `channel:${channel.id}`,
            label: channel.name,
            detail: provider.name,
            disabledChannel:
              !provider.enabled || !channel.enabled || channel.weight <= 0,
          });
        }
      }
    }
    return items;
  }, [t, groups.data, user, eligible, isAdmin, providers.data]);

  const selected = options.find((option) => option.value === source);
  const auth = useMemo(
    () => (selected ? playgroundAuth(selected.value, eligible) : null),
    [selected, eligible],
  );
  const queries = isAdmin ? [groups, keys, providers] : [groups, keys];
  const loading = !user || queries.some((query) => query.isLoading);
  const failed = queries.filter((query) => query.error);
  const loadFailed = !auth && !loading && failed.length > 0;
  const unavailable =
    !auth && !loading && failed.length === 0
      ? t(
          source.startsWith("key:")
            ? "playground.apiKeyUnavailable"
            : "playground.sourceUnavailable",
        )
      : null;
  return {
    userId: user?.id,
    isAdmin,
    selected,
    options,
    auth,
    loading,
    unavailable,
    loadError: loadFailed ? t("playground.sourcesLoadFailed") : null,
    error: failed.length > 0,
    retrying: failed.some((query) => query.isValidating),
    retry: () => Promise.all(failed.map((query) => query.mutate())),
  };
}

export function usePlaygroundRouting(
  session: PlaygroundSession,
): PlaygroundRouting {
  const { t } = useTranslation();
  const {
    prefs: { source },
    reconciled,
    tab,
  } = session.snapshot();
  const {
    auth,
    userId,
    loadError,
    retrying: retryingSources,
    ...sources
  } = useSources(source);
  const { data: marketplace } = useMarketplaceModels();
  const models = useSWR<ModelTarget[], Error>(
    auth && userId ? ["playground/models", userId, source] : null,
    auth ? () => listPlaygroundModels(auth, source) : null,
    {
      dedupingInterval: 0,
      keepPreviousData: false,
      shouldRetryOnError: false,
    },
  );
  const records = useMemo(() => {
    if (!models.data) return [];
    const metadata = new Map(
      marketplace?.map((record) => [record.model_id, record]),
    );
    return models.data.map((model) => ({
      ...model,
      vendor: metadata.get(model.id)?.models_dev_provider,
    }));
  }, [models.data, marketplace]);

  const changing = reconciled !== source;
  useEffect(() => {
    if (models.data && !models.isValidating && !models.error) {
      session.reconcile(source, models.data);
    }
  }, [session, source, models.data, models.isValidating, models.error]);

  const retry = loadError
    ? sources.retry
    : models.error
      ? () => models.mutate()
      : undefined;
  const loading =
    !sources.unavailable &&
    !loadError &&
    !models.error &&
    (changing || models.isLoading);
  const error = loadError ?? sources.unavailable ?? models.error?.message;

  return {
    sources: { ...sources, tab, setTab: (tab) => session.update({ tab }) },
    auth: models.data && !changing && !models.error ? auth : null,
    records,
    loading,
    error,
    blocked: error || t(loading ? "common.loading" : "playground.errorNoModel"),
    retry,
    retrying: loadError ? retryingSources : models.isValidating,
  };
}

export interface PlaygroundRouting {
  sources: {
    isAdmin: boolean;
    tab: SourceTab;
    setTab: (tab: SourceTab) => void;
    selected?: SourceOption;
    options: SourceOption[];
    loading: boolean;
    error: boolean;
    unavailable: string | null;
    retry: () => Promise<unknown>;
  };
  auth: PlaygroundAuth | null;
  records: PlaygroundModel[];
  loading: boolean;
  error?: string;
  blocked: string;
  retry?: () => Promise<unknown>;
  retrying: boolean;
}
