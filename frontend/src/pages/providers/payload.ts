import type {
  ChannelModelOverride,
  CreateMonoizeChannelInput,
  CreateProviderInput,
  UpdateProviderInput,
} from "@/lib/api";
import { patchFromDraft } from "@/lib/capabilities";
import { normalizeMultiplier } from "@/lib/exact-decimal";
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
        multiplier:
          normalizeMultiplier(row.multiplier) ?? row.multiplier.trim(),
      },
    ]),
  );
}

/** Returns the parsed header map, `null` for empty input, or `undefined` when invalid. */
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
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(
    parsed as Record<string, unknown>,
  )) {
    out[key.trim()] = String(value);
  }
  return Object.keys(out).length > 0 ? out : null;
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
    proxy_url: channel.proxy_url.trim() || null,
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
    honor_rate_limit_override: form.honor_rate_limit_override,
    active_probe_interval_seconds_override:
      form.active_probe_interval_seconds_override,
    active_probe_success_threshold_override:
      form.active_probe_success_threshold_override,
    active_probe_model_override:
      form.active_probe_model_override.trim() || null,
    active_probe_stream_override: form.active_probe_stream_override,
    request_timeout_ms_override: form.request_timeout_ms_override,
    extra_fields_whitelist: form.extra_fields_whitelist,
    strip_cross_protocol_nested_extra: form.strip_cross_protocol_nested_extra,
    allow_free_when_unpriced_override: form.allow_free_when_unpriced_override,
    allow_free_when_missing_usage_override:
      form.allow_free_when_missing_usage_override,
    group_ids: form.group_ids,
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
