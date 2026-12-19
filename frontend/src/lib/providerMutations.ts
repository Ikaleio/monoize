import { mutate } from "swr";
import { api, type Provider } from "./api";

type QueuedReorder = {
  ids: string[];
  fallbackVersions: Record<string, string>;
};

// Newest `updated_at` returned by any Provider write. Server versions only
// grow, so a failed write never invalidates an entry; it can only be stale.
const latestUpdatedAt = new Map<string, string>();
const providerChains = new Map<string, Promise<unknown>>();
let queuedReorder: QueuedReorder | null = null;
let reorderFlight: Promise<void> | null = null;

const VERSION_PATTERN = /^(.+T\d{2}:\d{2}:\d{2})(?:\.(\d{1,9}))?(.*)$/;

// Writes advance a version by as little as 1 ns, below `Date` precision, so
// compare whole seconds and the nanosecond fraction separately.
function versionKey(version: string): [number, number] {
  const match = VERSION_PATTERN.exec(version);
  if (!match) {
    return [Date.parse(version), 0];
  }
  return [
    Date.parse(match[1] + match[3]),
    Number((match[2] ?? "").padEnd(9, "0")),
  ];
}

function isNewer(left: string, right: string): boolean {
  const [leftSeconds, leftNanos] = versionKey(left);
  const [rightSeconds, rightNanos] = versionKey(right);
  return (
    leftSeconds > rightSeconds ||
    (leftSeconds === rightSeconds && leftNanos > rightNanos)
  );
}

// A caller token newer than the remembered one (for example from a list
// refresh after another tab's write) must win, or the CAS would reject it.
function providerVersion(id: string, fallback?: string): string | undefined {
  const known = latestUpdatedAt.get(id);
  if (!known || !fallback) {
    return known || fallback;
  }
  return isNewer(known, fallback) ? known : fallback;
}

/** Records the `updated_at` returned by a successful Provider write. */
export function rememberProviderVersion(id: string, updatedAt: string) {
  const known = latestUpdatedAt.get(id);
  if (!known || isNewer(updatedAt, known)) {
    latestUpdatedAt.set(id, updatedAt);
  }
}

/** Drops the version of a deleted Provider. */
export function forgetProviderVersion(id: string) {
  latestUpdatedAt.delete(id);
}

function applyReorderTimestamp(
  providersKey: string,
  ids: string[],
  updatedAt: string,
) {
  for (const id of ids) {
    rememberProviderVersion(id, updatedAt);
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
        // A Provider without a known version is sent without an expectation.
        const expected = Object.fromEntries(
          current.ids.flatMap((id) => {
            const version = providerVersion(id, current.fallbackVersions[id]);
            return version ? [[id, version]] : [];
          }),
        );
        const result = await api.reorderProviders(current.ids, expected);
        if (result.updated_at) {
          applyReorderTimestamp(providersKey, current.ids, result.updated_at);
        }
      }
    } catch (error) {
      queuedReorder = null;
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
      const version = providerVersion(providerId, expectedUpdatedAt);
      try {
        const result = await api.setChannelEnabled(
          providerId,
          channelId,
          enabled,
          version,
        );
        rememberProviderVersion(result.id, result.updated_at);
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
