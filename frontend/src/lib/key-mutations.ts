import { mutate } from "swr";
import { api } from "./api";
import type { ApiKey, CreateApiKeyInput, UpdateApiKeyInput } from "./key-types";
import { SWR_KEYS } from "./swr";

// `revision` is only given where keys live in a config file; `api` explains it.

export async function createApiKey(
  input: CreateApiKeyInput,
  revision?: string,
) {
  const result = await api.createApiKey(input, revision);
  // The answer has no place in the list yet.
  mutate(SWR_KEYS.API_KEYS);
  mutate(SWR_KEYS.STATS);
  return result;
}

/** Shows `next` at once, and the old list again when the write fails. */
async function writeKeys<T>(
  current: ApiKey[],
  next: ApiKey[],
  write: () => Promise<T>,
): Promise<T> {
  mutate(SWR_KEYS.API_KEYS, next, false);
  try {
    return await write();
  } catch (error) {
    mutate(SWR_KEYS.API_KEYS, current, false);
    throw error;
  }
}

export async function updateApiKeyOptimistic(
  keyId: string,
  input: UpdateApiKeyInput,
  currentKeys: ApiKey[],
  revision?: string,
) {
  const result = await writeKeys(
    currentKeys,
    currentKeys.map((key) => (key.id === keyId ? { ...key, ...input } : key)),
    () => api.updateApiKey(keyId, input, revision),
  );
  mutate(
    SWR_KEYS.API_KEYS,
    (keys: ApiKey[] | undefined) =>
      keys?.map((key) => (key.id === keyId ? result : key)),
    false,
  );
  mutate(SWR_KEYS.API_KEYS);
  return result;
}

/** SA-TX: moves `amountUsd` from the owner's wallet into the key's sub-account (TM-UI6). */
export async function transferToSubAccountAndRefresh(
  keyId: string,
  amountUsd: string,
) {
  const result = await api.transferToSubAccount(keyId, {
    amount_usd: amountUsd,
  });
  mutate(
    SWR_KEYS.API_KEYS,
    (keys: ApiKey[] | undefined) =>
      keys?.map((k) =>
        k.id === keyId
          ? {
              ...k,
              sub_account_balance_nano_usd: result.api_key_balance_nano_usd,
              sub_account_balance_usd: nanoToUsdDecimalString(
                result.api_key_balance_nano_usd,
              ),
            }
          : k,
      ),
    false,
  );
  mutate(SWR_KEYS.API_KEYS);
  return result;
}

function nanoToUsdDecimalString(nano: string): string {
  const value = BigInt(nano);
  const negative = value < 0n;
  const absolute = negative ? -value : value;
  const fraction = (absolute % 1_000_000_000n)
    .toString()
    .padStart(9, "0")
    .replace(/0+$/, "");
  const whole = (absolute / 1_000_000_000n).toString();
  return `${negative ? "-" : ""}${whole}${fraction ? `.${fraction}` : ""}`;
}

export async function deleteApiKeyOptimistic(
  keyId: string,
  currentKeys: ApiKey[],
  revision?: string,
) {
  await writeKeys(
    currentKeys,
    currentKeys.filter((key) => key.id !== keyId),
    () => api.deleteApiKey(keyId, revision),
  );
  mutate(SWR_KEYS.API_KEYS);
  mutate(SWR_KEYS.STATS);
}

export async function batchDeleteApiKeysOptimistic(
  keyIds: string[],
  currentKeys: ApiKey[],
  revision?: string,
) {
  await writeKeys(
    currentKeys,
    currentKeys.filter((key) => !keyIds.includes(key.id)),
    () => api.batchDeleteApiKeys(keyIds, revision),
  );
  mutate(SWR_KEYS.API_KEYS);
  mutate(SWR_KEYS.STATS);
}
