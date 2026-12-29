import * as features from "@/features";
import type {
  ChannelModelOverride,
  CreateMonoizeChannelInput,
  CreateProviderInput,
  UpdateProviderInput,
} from "@/lib/api";
import { patchFromDraft } from "@/lib/capabilities";
import {
  channelResponsesInput,
  responsesEqual,
  type ChannelRow,
  type ModelOverrideRow,
  type ModelRow,
  type ProviderForm,
} from "./shared";

function modelMap(rows: ModelRow[]) {
  return Object.fromEntries(
    rows.map((row) => [
      row.model.trim(),
      {
        redirect: row.redirect.trim() || null,
      },
    ]),
  );
}

export const MAX_EXTRA_HEADERS = 32;
const FORBIDDEN_HEADER =
  /^(?:host|content-length|transfer-encoding|connection|keep-alive|upgrade|expect|te|trailer)$/i;
const FORBIDDEN_CLIENT_HEADER =
  /^(?:authorization|x-api-key|x-goog-api-key|api-key|cookie|proxy-authorization|x-monoize-.*)$/i;
const HEADER_NAME = /^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/;
const PASSTHROUGH_PREFIX = /^re(?:gex)?:/i;
const utf8 = new TextEncoder();

function exceedsBytes(text: string, limit: number) {
  // Each UTF-16 code unit contributes at most three UTF-8 bytes.
  return (
    text.length > limit ||
    (text.length * 3 > limit && utf8.encode(text).length > limit)
  );
}

function validHeaderTemplate(value: string): boolean {
  const token = "{client_header:";
  let cursor = 0;
  while (true) {
    const start = value.indexOf(token, cursor);
    if (start === -1) return true;
    let i = start + token.length;
    let pipe = -1;
    let depth = 0;
    let closed = false;
    for (; i < value.length; i++) {
      const ch = value[i];
      if (ch === "{") {
        depth++;
      } else if (ch === "}") {
        if (depth === 0) {
          closed = true;
          break;
        }
        depth--;
      } else if (ch === "|" && depth === 0 && pipe === -1) {
        pipe = i;
      }
    }
    if (!closed) return false;
    const nameEnd = pipe === -1 ? i : pipe;
    const clientName = value.slice(start + token.length, nameEnd).trim();
    if (
      !clientName ||
      !HEADER_NAME.test(clientName) ||
      FORBIDDEN_CLIENT_HEADER.test(clientName)
    ) {
      return false;
    }
    cursor = i + 1;
  }
}

function validPassthroughRegex(pattern: string): boolean {
  if (!pattern) return false;
  try {
    // Strip leading Rust inline flags (e.g. `(?i)`) that JS RegExp rejects.
    new RegExp(pattern.replace(/^\(\?[imsuxU-]+\)/, ""));
    return true;
  } catch {
    return false;
  }
}

/** Returns the parsed header map, `null` for empty input, or `undefined` when invalid. */
/** How the connections of a Channel leave the node, as the API takes it. */
export function channelEgress({
  proxy_url,
  ip_version,
}: Pick<ChannelRow, "proxy_url" | "ip_version">) {
  return { proxy_url: proxy_url.trim() || null, ip_version };
}

export function parseExtraHeaders(
  raw: string,
): Record<string, string> | null | undefined {
  const text = raw.trim();
  if (!text) return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return undefined;
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed))
    return undefined;
  const entries = Object.entries(parsed);
  if (!entries.length) return null;
  if (entries.length > MAX_EXTRA_HEADERS) return undefined;
  const out: Record<string, string> = Object.create(null);
  const seen = new Set<string>();
  for (const [rawName, rawValue] of entries) {
    const name = rawName.trim();
    const value = name === "*" && rawValue === true ? "true" : rawValue;
    if (
      !name ||
      typeof value !== "string" ||
      /[\r\n]/.test(rawName) ||
      /[^\t\x20-\x7e]/.test(value) ||
      exceedsBytes(name, 128) ||
      exceedsBytes(value, 4096)
    )
      return undefined;
    if (PASSTHROUGH_PREFIX.test(name)) {
      const pattern = name.slice(name.indexOf(":") + 1).trim();
      if (!validPassthroughRegex(pattern)) return undefined;
      if (seen.has(name.toLowerCase())) return undefined;
      seen.add(name.toLowerCase());
      out[name] = value;
      continue;
    }
    const lower = name.toLowerCase();
    if (
      FORBIDDEN_HEADER.test(name) ||
      !HEADER_NAME.test(name) ||
      seen.has(lower) ||
      (name !== "*" && !validHeaderTemplate(value))
    )
      return undefined;
    seen.add(lower);
    out[name] = value;
  }
  return out;
}

/** An API type needs a pattern and is hidden without one, so it is sent only with a pattern. */
export function modelOverrideInput(
  row: ModelOverrideRow,
): ChannelModelOverride {
  const pattern = row.pattern.trim() || undefined;
  const apiType = pattern ? row.api_type : undefined;
  const capabilities = patchFromDraft(row.capabilities);
  return {
    pattern,
    api_type: apiType,
    chat_dialect:
      apiType === "chat_completion"
        ? (row.chat_dialect ?? "generic")
        : undefined,
    responses: apiType === "responses" ? row.responses : undefined,
    capabilities:
      Object.keys(capabilities).length > 0 ? capabilities : undefined,
  };
}

function channelInput(
  channel: ChannelRow,
  original?: ChannelRow,
): CreateMonoizeChannelInput {
  return {
    id: channel.id || undefined,
    name: channel.name.trim(),
    provider_type: channel.provider_type,
    base_url: channel.base_url.trim(),
    api_key: channel.api_key.trim() || undefined,
    weight: channel.weight,
    enabled: channel.enabled,
    models: modelMap(channel.models),
    passive_failure_count_threshold_override:
      channel.passive_failure_count_threshold_override,
    passive_cooldown_seconds_override:
      channel.passive_cooldown_seconds_override,
    passive_window_seconds_override: channel.passive_window_seconds_override,
    passive_rate_limit_cooldown_seconds_override:
      channel.passive_rate_limit_cooldown_seconds_override,
    honor_rate_limit_override: channel.honor_rate_limit_override,
    active_probe_interval_seconds_override:
      channel.active_probe_interval_seconds_override,
    active_probe_success_threshold_override:
      channel.active_probe_success_threshold_override,
    active_probe_model_override:
      channel.active_probe_model_override.trim() || null,
    active_probe_stream_override: channel.active_probe_stream_override,
    affinity_enabled_override: channel.affinity_enabled_override,
    affinity_idle_ttl_seconds_override:
      channel.affinity_idle_ttl_seconds_override,
    affinity_failback_mode_override: channel.affinity_failback_mode_override,
    affinity_failback_delay_seconds_override:
      channel.affinity_failback_delay_seconds_override,
    ...channelEgress(channel),
    extra_headers: parseExtraHeaders(channel.extra_headers) ?? null,
    session_affinity_auto: channel.session_affinity_auto,
    websocket_supported: channel.websocket_supported,
    responses: channelResponsesInput(channel, original),
    chat_dialect: channel.chat_dialect,
    model_overrides: channel.model_overrides.map(modelOverrideInput),
  };
}

function channelComparable(channel: ChannelRow) {
  return {
    ...channelInput(channel),
    responses: channel.provider_type === "responses" ? channel.responses : null,
  };
}

function channelsChanged(next: ChannelRow[], previous: ChannelRow[]): boolean {
  if (next.length !== previous.length) return true;
  return next.some((channel, index) => {
    const original = previous[index];
    if (channel.id !== original.id) return true;
    if (!responsesEqual(channel.responses, original.responses)) return true;
    return (
      JSON.stringify(channelComparable(channel)) !==
      JSON.stringify(channelComparable(original))
    );
  });
}

function providerFields(
  form: ProviderForm,
): Omit<CreateProviderInput, "channels"> {
  return {
    name: form.name.trim(),
    enabled: form.enabled,
    priority: form.priority,
    max_retries: form.max_retries,
    channel_max_retries: form.channel_max_retries,
    channel_retry_interval_ms: form.channel_retry_interval_ms,
    circuit_breaker_enabled: form.circuit_breaker_enabled,
    per_model_circuit_break: form.per_model_circuit_break,
    transforms: form.transforms,
    media_policy: form.media_policy,
    downstream_wire: {},
    capability_overrides: form.capability_overrides,
    honor_rate_limit_override: form.honor_rate_limit_override,
    active_probe_interval_seconds_override:
      form.active_probe_interval_seconds_override,
    active_probe_success_threshold_override:
      form.active_probe_success_threshold_override,
    active_probe_model_override:
      form.active_probe_model_override.trim() || null,
    active_probe_stream_override: form.active_probe_stream_override,
    request_timeout_ms_override: form.request_timeout_ms_override,
    forwarding: form.forwarding,
    ...(features.prices && {
      allow_free_when_unpriced_override: form.allow_free_when_unpriced_override,
      allow_free_when_missing_usage_override:
        form.allow_free_when_missing_usage_override,
    }),
    ...(features.groups && { group_ids: form.group_ids }),
  };
}

export function buildCreateProviderInput(
  form: ProviderForm,
): CreateProviderInput {
  return {
    ...providerFields(form),
    channels: form.channels.map((channel) => channelInput(channel)),
  };
}

/**
 * Build a delta-only Provider PUT payload guarded by `expected_updated_at`.
 * Untouched `channels` are omitted completely so concurrent Channel updates are never overwritten.
 */
export function buildUpdateProviderInput(
  form: ProviderForm,
  original: ProviderForm,
  expectedUpdatedAt: string,
): UpdateProviderInput {
  const next = providerFields(form);
  const prev = providerFields(original);
  const delta: UpdateProviderInput = { expected_updated_at: expectedUpdatedAt };
  const assignIfChanged = <
    K extends keyof Omit<CreateProviderInput, "channels">,
  >(
    key: K,
  ) => {
    if (JSON.stringify(next[key]) !== JSON.stringify(prev[key])) {
      delta[key] = next[key];
    }
  };
  for (const key of Object.keys(next) as Array<
    keyof Omit<CreateProviderInput, "channels">
  >) {
    assignIfChanged(key);
  }
  if (channelsChanged(form.channels, original.channels)) {
    const originalById = new Map(
      original.channels
        .filter((channel) => channel.id)
        .map((channel) => [channel.id, channel]),
    );
    delta.channels = form.channels.map((channel) =>
      channelInput(
        channel,
        channel.id ? originalById.get(channel.id) : undefined,
      ),
    );
  }
  return delta;
}
