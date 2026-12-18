import { mutate } from "swr";
import { api, type Provider } from "./api";

type QueuedReorder = {
  ids: string[];
  fallbackVersions: Record<string, string>;
};

const latestUpdatedAt = new Map<string, string>();
const providerChains = new Map<string, Promise<unknown>>();
let queuedReorder: QueuedReorder | null = null;
let reorderFlight: Promise<void> | null = null;

function applyReorderTimestamp(
  providersKey: string,
  ids: string[],
  updatedAt: string,
) {
  for (const id of ids) {
    latestUpdatedAt.set(id, updatedAt);
    mutate(
      `/providers/${id}`,
      (detail: Provider | undefined) =>
        detail ? { ...detail, updated_at: updatedAt } : detail,
      false,
    );
  }
  mutate(
    providersKey,
    (list: Provider[] | undefined) =>
      list?.map((provider) =>
        ids.includes(provider.id)
          ? { ...provider, updated_at: updatedAt }
          : provider,
      ),
    false,
  );
}

// Coalesce consecutive reorder clicks while feeding each settled `updated_at`
// into the next request so optimistic CAS never rejects back-to-back moves.
export async function reorderProvidersSerialized(
  providersKey: string,
  nextProviders: Provider[],
): Promise<void> {
  const ids = nextProviders.map((provider) => provider.id);
  const fallbackVersions = Object.fromEntries(
    nextProviders.map((provider) => [provider.id, provider.updated_at]),
  );
  mutate(
    providersKey,
    nextProviders.map((provider, priority) => ({ ...provider, priority })),
    false,
  );
  queuedReorder = { ids, fallbackVersions };
  if (reorderFlight) {
    return reorderFlight;
  }

  const run = (async () => {
    try {
      while (queuedReorder) {
        const current = queuedReorder;
        queuedReorder = null;
        const expected = Object.fromEntries(
          current.ids.map((id) => [
            id,
            latestUpdatedAt.get(id) ?? current.fallbackVersions[id],
          ]),
        );
        const result = await api.reorderProviders(current.ids, expected);
        if (result.updated_at) {
          applyReorderTimestamp(providersKey, current.ids, result.updated_at);
        }
      }
    } catch (error) {
      queuedReorder = null;
      latestUpdatedAt.clear();
      throw error;
    } finally {
      reorderFlight = null;
      mutate(providersKey);
    }
  })();

  reorderFlight = run;
  return run;
}

// Serialize channel toggles per Provider so rapid flips reuse each prior
// response's `updated_at` instead of racing on the same parent CAS token.
export async function setChannelEnabledSerialized(
  providersKey: string,
  marketplaceModelsKey: string,
  providerId: string,
  channelId: string,
  enabled: boolean,
  expectedUpdatedAt?: string,
): Promise<Provider> {
  const patchChannel =
    (value: boolean) => (providers: Provider[] | undefined) =>
      providers?.map((provider) =>
        provider.id !== providerId
          ? provider
          : {
              ...provider,
              channels: provider.channels.map((ch) =>
                ch.id === channelId ? { ...ch, enabled: value } : ch,
              ),
            },
      );
  mutate(providersKey, patchChannel(enabled), false);

  const prior = providerChains.get(providerId) ?? Promise.resolve();
  const next = prior
    .catch(() => undefined)
    .then(async () => {
      const version = latestUpdatedAt.get(providerId) ?? expectedUpdatedAt;
      try {
        const result = await api.setChannelEnabled(
          providerId,
          channelId,
          enabled,
          version,
        );
        latestUpdatedAt.set(result.id, result.updated_at);
        mutate(`/providers/${providerId}`, result, false);
        mutate(
          providersKey,
          (list: Provider[] | undefined) =>
            list?.map((provider) =>
              provider.id !== providerId
                ? provider
                : {
                    ...provider,
                    updated_at: result.updated_at,
                    channels: provider.channels.map((ch) =>
                      ch.id === channelId
                        ? (result.channels.find((r) => r.id === channelId) ??
                          ch)
                        : ch,
                    ),
                  },
            ),
          false,
        );
        return result;
      } catch (error) {
        latestUpdatedAt.delete(providerId);
        mutate(providersKey, patchChannel(!enabled), false);
        mutate(providersKey);
        mutate(`/providers/${providerId}`);
        throw error;
      }
    });

  const tracked = next.finally(() => {
    if (providerChains.get(providerId) === tracked) {
      providerChains.delete(providerId);
      mutate(providersKey);
      mutate(marketplaceModelsKey);
    }
  });
  providerChains.set(providerId, tracked);
  return next;
}
