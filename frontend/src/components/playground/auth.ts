import { api, type ApiKey } from "@/lib/api";
import type { ModelTarget, ModelKind } from "./prefs";

export interface PlaygroundAuth {
  headers: Record<string, string>;
  credentials: RequestCredentials;
}

export function isEligibleKey(key: ApiKey, now = Date.now()): boolean {
  return Boolean(
    key.key &&
    key.enabled &&
    (!key.expires_at || Date.parse(key.expires_at) > now),
  );
}

// Only the source id goes into preferences and SWR keys, never these headers.
export function playgroundAuth(
  source: string,
  keys: ApiKey[],
): PlaygroundAuth | null {
  const headers: Record<string, string> = {
    "x-monoize-internal-source": "playground",
  };
  if (source.startsWith("key:")) {
    const key = keys.find((key) => key.id === source.slice(4));
    if (!key || !isEligibleKey(key)) return null;
    headers.authorization = `Bearer ${key.key}`;
    return { credentials: "omit", headers };
  }
  if (source.startsWith("channel:")) {
    headers["x-monoize-playground-channel"] = source.slice(8);
  } else if (source === "lowest") {
    headers["x-monoize-playground-group"] = "__lowest_price__";
  } else if (source.startsWith("group:")) {
    headers["x-monoize-playground-group"] = source.slice(6);
  } else if (source !== "auto") {
    return null;
  }
  return { credentials: "include", headers };
}

export async function classifyModels(
  models: string[],
  source: string,
  signal?: AbortSignal,
): Promise<ModelTarget[]> {
  const channel_id = source.startsWith("channel:")
    ? source.slice(8)
    : undefined;
  const result: ModelTarget[] = [];
  for (let offset = 0; offset < models.length; offset += 2000) {
    const batch = models.slice(offset, offset + 2000);
    const kinds = await api.request<
      Record<string, { kind: ModelKind | "other"; image_input: boolean | null }>
    >("/playground/model-kinds", {
      method: "POST",
      signal,
      body: JSON.stringify({ models: batch, channel_id }),
    });
    for (const id of batch) {
      const { kind, image_input } = kinds[id];
      if (kind !== "other") result.push({ id, kind, image_input });
    }
  }
  return result;
}

export async function listPlaygroundModels(
  auth: PlaygroundAuth,
  source: string,
): Promise<ModelTarget[]> {
  const response = await fetch("/api/v1/models", {
    ...auth,
    cache: "no-store",
  });
  if (!response.ok) {
    const body = await response.json().catch(() => null);
    throw new Error(
      body?.error?.message || body?.error?.code || `HTTP ${response.status}`,
    );
  }
  const { data }: { data: { id: string }[] } = await response.json();
  return classifyModels(
    data.map(({ id }) => id),
    source,
  );
}
