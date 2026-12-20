//! Process settings. Only the database and listener are needed before lookup.
mod api;
mod store;
pub(crate) use api::{get, update};
pub(crate) use store::{bootstrap, poll, seed};

use crate::{captcha::CapVerifier, client_ip::TrustedProxyConfig, node_config::NodeSettings};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{Arc, LazyLock};
use tokio::sync::watch;

const MIB: usize = 1 << 20;
const GIB: usize = 1 << 30;

// Keep the wire schema, defaults and validation bounds together. The editor
// receives the same bounds that the server enforces.
macro_rules! options {
    (numbers { $($field:ident: $default:expr, $min:expr, $max:expr;)* }
     strings { $($text:ident: $value:expr;)* }) => {
        #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        pub struct Options {
            $(pub $field: usize,)*
            $(pub $text: String,)*
        }
        impl Default for Options {
            fn default() -> Self {
                Self { $($field: $default,)* $($text: $value.into(),)* }
            }
        }
        fn ranges() -> &'static [(&'static str, usize, usize)] {
            &[$((stringify!($field), $min, $max),)*]
        }
    }
}

options! {
    numbers {
        memory_limit_bytes: 0, 0, 1024 * 1024 * GIB;
        memory_target_bytes: 0, 0, 1024 * 1024 * GIB;
        memory_low_bytes: 0, 0, 1024 * 1024 * GIB;
        memory_recovery_secs: 3, 1, 3600;
        payload_memory_threshold_bytes: MIB, 1, 1024 * GIB;
        worker_threads: 0, 0, 1024;
        max_blocking_threads: 0, 0, 4096;
        http_body_max_bytes: 0, 0, crate::payload::WIRE_LIMIT;
        payload_spool_max_bytes: 64 * GIB, 1, 1024 * 1024 * GIB;
        upstream_discovery_max_bytes: 32 * MIB, 1, GIB;
        responses_ws_message_max_bytes: 128 * MIB, 1, 2 * GIB;
        responses_ws_connection_max_bytes: 8 * GIB, 1, 1024 * GIB;
        responses_ws_history_max_bytes: 128 * MIB, 1, 2 * GIB;
        responses_ws_history_max_items: 65_536, 1, 1_000_000;
        responses_ws_max_turns: 8192, 1, 1_000_000;
        responses_ws_max_age_secs: 3600, 1, 604_800;
        responses_ws_sse_frame_max_bytes: 128 * MIB, 1, 2 * GIB;
        responses_ws_sse_buffer_max_bytes: 256 * MIB, 1, 4 * GIB;
        responses_ws_queue_max_bytes: 256 * MIB, 1, 8 * GIB;
        responses_ws_shared_queue_max_bytes: 2 * GIB, 1, 128 * GIB;
        responses_ws_prefix_index_max_bytes: 64 * MIB, 1, 2 * GIB;
        responses_pool_max_idle: 4096, 1, 65_536;
        responses_pool_channel_connections: 512, 1, 65_536;
        responses_pool_spares_per_route: 2, 0, 256;
        responses_pool_spare_ttl_secs: 60, 1, 3600;
        responses_pool_session_ttl_secs: 600, 1, 3600;
        responses_pool_max_age_secs: 3300, 1, 3600;
        response_history_max_items: 65_536, 1, 1_000_000;
        response_history_max_entry_bytes: 128 * MIB, 1, 2 * GIB;
        response_history_max_bytes: 512 * MIB, 1, 128 * GIB;
        response_history_max_entries: 4096, 1, 10_000_000;
        response_history_ttl_secs: 1800, 1, 604_800;
        request_capture_max_attempts: 32, 1, 4096;
        request_capture_max_frames: 32_768, 1, 10_000_000;
        request_capture_max_frame_bytes: 4 * MIB, 1, GIB;
        request_capture_max_session_bytes: 64 * MIB, 8192, 2 * GIB;
        request_log_buffer_entries: 16_384, 1, 100_000;
        request_log_spool_max_bytes: 4 * GIB, 4096, 1024 * GIB;
        request_log_spool_entry_max_bytes: 16 * MIB, 4096, GIB;
        request_log_sse_max_connections_per_user: 16, 1, 10_000;
        request_log_model_filter_max_terms: 32, 1, 32;
        last_used_buffer_entries: 50_000, 1, 10_000_000;
        last_used_flush_chunk_entries: 400, 1, 400;
        api_key_cache_capacity: 50_000, 1, 10_000_000;
        balance_cache_capacity: 50_000, 1, 10_000_000;
        api_key_batch_delete_max_ids: 400, 1, 400;
        session_cleanup_interval_seconds: 3600, 1, 604_800;
        channel_affinity_max_entries: 65_536, 1, 10_000_000;
        channel_affinity_cleanup_interval_seconds: 60, 1, 604_800;
        channel_health_max_entries: 50_000, 1, 10_000_000;
        channel_passive_failure_sample_max_entries: 4096, 1, 1_000_000;
        provider_reorder_max_ids: 199, 1, 199;
        image_transform_cache_max_bytes: 4 * GIB, 1, 1024 * GIB;
        image_transform_cache_max_entry_bytes: 128 * MIB, 1, 2 * GIB;
        image_transform_cache_max_files: 16_384, 1, 10_000_000;
        image_transform_cache_ttl_seconds: 86_400, 1, 31_536_000;
        image_transform_max_encoded_bytes: 64 * MIB, 1, 2 * GIB;
        image_transform_max_decoded_bytes: 256 * MIB, 1, 16 * GIB;
        image_transform_max_pixels: 64_000_000, 1, 1_000_000_000;
        image_transform_max_concurrency: 0, 0, 1024;
        image_transform_threads: 0, 0, 256;
        custom_js_memory_limit_bytes: 128 * MIB, 1, 4 * GIB;
        custom_js_stack_limit_bytes: MIB, 1, 16 * MIB;
        custom_js_fetch_max_bytes: 32 * MIB, 1, GIB;
        custom_js_fetch_max_calls: 32, 1, 4096;
        custom_js_max_concurrency: 8, 1, 1024;
        custom_js_source_max_bytes: MIB, 1, 64 * MIB;
        custom_js_timeout_ms: 30_000, 1, 3_600_000;
        recharge_order_ttl_secs: 3600, 1, 31_536_000;
        recharge_tick_interval_secs: 60, 1, 86_400;
        recharge_max_pending_orders: 10, 1, 100_000;
        config_poll_interval_seconds: 5, 1, 3600;
        metering_ship_interval_seconds: 10, 1, 86_400;
        metering_ship_batch_max_entries: 1000, 1, 2000;
        replica_metering_spool_max_bytes: 4 * GIB, 1, 1024 * GIB;
    }
    strings {
        storage: "auto";
        metrics_path: "/metrics";
        log_filter: "info,monoize=debug";
        trusted_proxy_cidrs: "127.0.0.0/8,::1/128";
        upstream_proxy_url: "";
        cap_api_endpoint: "";
        cap_secret_key: "";
        payload_spool_dir: "";
        request_log_spool_dir: "./data/request-log-spool";
        image_transform_cache_dir: "";
        node_role: "primary";
        primary_internal_url: "";
        replica_id: "";
        replica_token: "";
        replica_metering_spool_dir: "./data/replica-metering-spool";
    }
}

const SECRETS: &[&str] = &["replica_token", "cap_secret_key", "upstream_proxy_url"];

impl Options {
    fn value(&self) -> Value {
        serde_json::to_value(self).expect("runtime settings are JSON primitives")
    }

    pub(crate) fn node(&self) -> Result<NodeSettings, String> {
        use crate::node_config::NodeRole;
        use std::time::Duration;
        let optional = |s: &String| (!s.is_empty()).then(|| s.clone());
        Ok(NodeSettings {
            role: match self.node_role.as_str() {
                "primary" => NodeRole::Primary,
                "replica" => NodeRole::Replica,
                _ => return Err("node_role must be primary or replica".into()),
            },
            replica_primary_url: optional(&self.primary_internal_url),
            replica_token: optional(&self.replica_token),
            replica_id: optional(&self.replica_id),
            upstream_proxy_url: optional(&self.upstream_proxy_url),
            config_poll_interval: Duration::from_secs(self.config_poll_interval_seconds as u64),
            metering_ship_interval: Duration::from_secs(self.metering_ship_interval_seconds as u64),
            metering_ship_batch_max_entries: self.metering_ship_batch_max_entries,
            metering_spool_dir: std::path::PathBuf::from(&self.replica_metering_spool_dir),
            metering_spool_max_bytes: self.replica_metering_spool_max_bytes as u64,
        })
    }

    pub(crate) fn captcha(&self) -> Result<CapVerifier, String> {
        match (
            self.cap_api_endpoint.is_empty(),
            self.cap_secret_key.is_empty(),
        ) {
            (true, true) => Ok(CapVerifier::builtin()),
            (false, false) => {
                CapVerifier::configured(&self.cap_api_endpoint, self.cap_secret_key.clone())
            }
            _ => Err("cap_api_endpoint and cap_secret_key must be configured together".into()),
        }
    }

    pub(crate) fn validate(&self, dsn: &str) -> Result<(), String> {
        self.validate_resources()?;
        let values = self.value();
        for &(name, min, max) in ranges() {
            let n = values[name].as_u64().unwrap() as usize;
            if !(min..=max).contains(&n) {
                return Err(format!("{name} must be between {min} and {max}"));
            }
        }
        for (key, value) in values.as_object().unwrap() {
            if let Some(s) = value.as_str()
                && (s.len() > 8192 || s.chars().any(char::is_control))
            {
                return Err(format!("Invalid value for {key}"));
            }
        }
        validate_metrics_path(&self.metrics_path)?;
        if self.request_log_spool_dir.is_empty() || self.replica_metering_spool_dir.is_empty() {
            return Err("A durable spool directory is required".into());
        }
        if self.responses_ws_sse_buffer_max_bytes < self.responses_ws_sse_frame_max_bytes {
            return Err("responses_ws_sse_buffer_max_bytes must cover one SSE frame".into());
        }
        if self.responses_ws_connection_max_bytes < self.responses_ws_message_max_bytes {
            return Err("responses_ws_connection_max_bytes must cover one message".into());
        }
        if self.responses_ws_shared_queue_max_bytes < self.responses_ws_queue_max_bytes
            || self.responses_ws_queue_max_bytes < self.responses_ws_message_max_bytes
        {
            return Err("Queue sizes must satisfy shared queue >= lane queue >= message".into());
        }
        if self.response_history_max_entry_bytes > self.response_history_max_bytes {
            return Err("response_history_max_entry_bytes exceeds the total history budget".into());
        }
        if self.request_log_spool_entry_max_bytes > self.request_log_spool_max_bytes {
            return Err("request_log_spool_entry_max_bytes exceeds total log spool size".into());
        }
        if self.image_transform_cache_max_entry_bytes > self.image_transform_cache_max_bytes {
            return Err(
                "image_transform_cache_max_entry_bytes exceeds total image cache size".into(),
            );
        }
        if self.request_capture_max_frame_bytes > self.request_capture_max_session_bytes {
            return Err("request_capture_max_frame_bytes exceeds capture size".into());
        }
        self.node()?
            .validate_for_dsn(dsn)
            .map_err(|(_, message)| message)?;
        TrustedProxyConfig::parse(&self.trusted_proxy_cidrs)?;
        if !self.primary_internal_url.is_empty() {
            let url = reqwest::Url::parse(&self.primary_internal_url)
                .map_err(|_| "Invalid primary_internal_url")?;
            if !matches!(url.scheme(), "http" | "https")
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err("primary_internal_url requires an HTTP(S) base URL without credentials or query".into());
            }
        }
        self.captcha()?;
        tracing_subscriber::EnvFilter::try_new(&self.log_filter)
            .map_err(|_| "Invalid log_filter")?;
        Ok(())
    }

    /// Durable writers and node roles must finish before a replacement starts.
    pub fn needs_drain(&self, next: &Self) -> bool {
        self.resources().workers != next.resources().workers
            || self.node_role != next.node_role
            || self.request_log_spool_dir != next.request_log_spool_dir
            || (self.node_role == "replica"
                && (self.replica_id != next.replica_id
                    || self.replica_token != next.replica_token
                    || self.primary_internal_url != next.primary_internal_url
                    || self.replica_metering_spool_dir != next.replica_metering_spool_dir
                    || self.replica_metering_spool_max_bytes
                        != next.replica_metering_spool_max_bytes
                    || self.metering_ship_batch_max_entries
                        != next.metering_ship_batch_max_entries
                    || self.metering_ship_interval_seconds != next.metering_ship_interval_seconds))
    }
}

pub(crate) fn validate_metrics_path(p: &str) -> Result<(), String> {
    if !p.starts_with('/')
        || p.split('/').skip(1).any(|s| {
            s.is_empty()
                || s == "."
                || s == ".."
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
        || matches!(
            p.split('/').nth(1),
            Some(
                "api"
                    | "v1"
                    | "v1beta"
                    | "dashboard"
                    | "health"
                    | "internal"
                    | "assets"
                    | "balance"
                    | "models"
                    | "admin"
                    | "user"
                    | "presets"
                    | "codex"
                    | "pay"
            )
        )
    {
        return Err("metrics_path must be a non-reserved absolute URL path".into());
    }
    Ok(())
}

// The standalone server owns one node per process. Readers never do database
// I/O and retain a coherent snapshot while creating a connection or a job.
static CURRENT: LazyLock<watch::Sender<Arc<Options>>> =
    LazyLock::new(|| watch::channel(Arc::new(Options::default())).0);

/// Get the active process limits without querying the database.
pub fn current() -> Arc<Options> {
    CURRENT.borrow().clone()
}

/// Subscribe to validated, committed changes for this node.
pub fn subscribe() -> watch::Receiver<Arc<Options>> {
    CURRENT.subscribe()
}
pub(crate) fn publish(next: Options) {
    CURRENT.send_if_modified(|current| {
        if **current == next {
            return false;
        }
        *current = Arc::new(next);
        true
    });
}

pub(crate) async fn wait_interval(interval: impl Fn() -> std::time::Duration) {
    let start = tokio::time::Instant::now();
    let mut updates = subscribe();
    loop {
        tokio::select! {
            _=tokio::time::sleep_until(start+interval())=>return,
            _=updates.changed()=>{}
        }
    }
}
