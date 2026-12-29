/**
 * Settings that every server node stores for itself (`/settings/runtime`), by settings
 * group. `advanced` entries stay folded until their value differs from the default.
 * Keys are the field names of `Options` in `src/runtime_settings.rs`; a new field needs
 * a place here. The `recharge_*` fields are on the payments page.
 */
export const SERVER_GROUPS = {
  "access.cap": {
    common: ["cap_api_endpoint", "cap_secret_key"],
    advanced: [],
  },
  "server.resources": {
    common: [
      "storage",
      "memory_limit_bytes",
      "memory_target_bytes",
      "memory_low_bytes",
      "worker_threads",
    ],
    advanced: [
      "max_blocking_threads",
      "memory_recovery_secs",
      "payload_memory_threshold_bytes",
      "payload_spool_dir",
      "payload_spool_max_bytes",
      "api_key_cache_capacity",
      "balance_cache_capacity",
      "last_used_buffer_entries",
      "last_used_flush_chunk_entries",
      "channel_affinity_max_entries",
      "channel_affinity_cleanup_interval_seconds",
      "channel_health_max_entries",
      "channel_passive_failure_sample_max_entries",
      "session_cleanup_interval_seconds",
      "api_key_batch_delete_max_ids",
      "provider_reorder_max_ids",
    ],
  },
  "server.network": {
    common: [
      "upstream_proxy_url",
      "trusted_proxy_cidrs",
      "http_body_max_bytes",
      "upstream_discovery_max_bytes",
      "metrics_path",
    ],
    advanced: [],
  },
  "server.websocket": {
    common: [
      "responses_ws_message_max_bytes",
      "responses_ws_max_age_secs",
      "responses_ws_max_turns",
      "responses_pool_channel_connections",
      "response_history_ttl_secs",
    ],
    advanced: [
      "responses_ws_connection_max_bytes",
      "responses_ws_history_max_bytes",
      "responses_ws_history_max_items",
      "responses_ws_sse_frame_max_bytes",
      "responses_ws_sse_buffer_max_bytes",
      "responses_ws_queue_max_bytes",
      "responses_ws_shared_queue_max_bytes",
      "responses_ws_prefix_index_max_bytes",
      "responses_pool_max_idle",
      "responses_pool_spares_per_route",
      "responses_pool_spare_ttl_secs",
      "responses_pool_session_ttl_secs",
      "responses_pool_max_age_secs",
      "response_history_max_bytes",
      "response_history_max_entry_bytes",
      "response_history_max_items",
      "response_history_max_entries",
    ],
  },
  "server.image": {
    common: [
      "image_transform_max_encoded_bytes",
      "image_transform_max_pixels",
      "image_transform_max_concurrency",
      "image_transform_cache_max_bytes",
      "image_transform_cache_ttl_seconds",
    ],
    advanced: [
      "image_transform_cache_dir",
      "image_transform_cache_max_entry_bytes",
      "image_transform_cache_max_files",
      "image_transform_max_decoded_bytes",
      "image_transform_threads",
    ],
  },
  "server.scripts": {
    common: [
      "custom_js_timeout_ms",
      "custom_js_memory_limit_bytes",
      "custom_js_max_concurrency",
    ],
    advanced: [
      "custom_js_fetch_max_calls",
      "custom_js_fetch_max_bytes",
      "custom_js_stack_limit_bytes",
      "custom_js_source_max_bytes",
    ],
  },
  "server.logs": {
    common: [
      "log_filter",
      "request_log_spool_max_bytes",
      "request_capture_max_session_bytes",
    ],
    advanced: [
      "request_log_spool_dir",
      "request_log_spool_entry_max_bytes",
      "request_log_buffer_entries",
      "request_log_sse_max_connections_per_user",
      "request_log_model_filter_max_terms",
      "request_capture_queue_max_bytes",
    ],
  },
  "server.nodes": {
    common: [
      "node_role",
      "primary_internal_url",
      "replica_id",
      "replica_token",
    ],
    advanced: [
      "config_poll_interval_seconds",
      "metering_ship_interval_seconds",
      "metering_ship_batch_max_entries",
      "replica_metering_spool_dir",
      "replica_metering_spool_max_bytes",
    ],
  },
} as const;

export type ServerGroupId = keyof typeof SERVER_GROUPS;
type ServerGroup = (typeof SERVER_GROUPS)[ServerGroupId];
export type ServerSettingId =
  ServerGroup["common"][number] | ServerGroup["advanced"][number];

/** The environment variable that seeds a setting on the first start of a node. */
export function serverSettingEnv(id: string): string {
  return id === "log_filter" ? "RUST_LOG" : `MONOIZE_${id.toUpperCase()}`;
}

function serverEntry(
  group: ServerGroupId,
  id: ServerSettingId,
  advanced: boolean,
) {
  return {
    id,
    group,
    server: true,
    advanced,
    labelKey: `runtime.${id}`,
    keywordsKey:
      group === "access.cap" ? "settings.keywordsCaptcha" : undefined,
    fields: [id, serverSettingEnv(id)],
  };
}

export const SERVER_ENTRIES = (
  Object.keys(SERVER_GROUPS) as ServerGroupId[]
).flatMap((group) => {
  const { common, advanced } = SERVER_GROUPS[group];
  return [
    ...common.map((id) => serverEntry(group, id, false)),
    ...advanced.map((id) => serverEntry(group, id, true)),
  ];
});
