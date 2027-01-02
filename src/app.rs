use crate::captcha::CapVerifier;
use crate::custom_transforms::CustomTransformStore;
use crate::db::DbPool;
use crate::model_capability_store::ModelCapabilityStore;
use crate::model_registry_store::ModelRegistryStore;
use crate::node_config::NodeSettings;
use crate::provider_store::MonoizeRoutingStore;
use crate::request_capture::RequestCaptureStore;
use crate::settings::SettingsStore;
use crate::users::{InsertRequestLog, UserRole, UserStore};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use dashmap::DashMap;
use monoize_core::client_ip::TrustedProxyConfig;
use monoize_core::error::{AppError, AppResult};
use monoize_core::exact_decimal::Multiplier;
use monoize_core::gateway::{
    Gateway, GatewayInputs,
    tasks::{TaskRegistration, TaskTracker},
};
use monoize_core::http_clients::HttpClients;
use monoize_core::image_transform_cache::ImageTransformCache;
use monoize_core::monoize_routing::MonoizeRuntimeConfig;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::sync::Mutex;
use tokio::time::sleep;

use tower_http::cors::CorsLayer;
use tower_http::set_header::SetResponseHeaderLayer;

static LEGACY_BARE_STARTUP: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Marks that Full Monoize was started without the explicit `serve` subcommand.
pub fn mark_legacy_bare_startup() {
    LEGACY_BARE_STARTUP.store(true, std::sync::atomic::Ordering::Release);
}

pub fn is_legacy_bare_startup() -> bool {
    LEGACY_BARE_STARTUP.load(std::sync::atomic::Ordering::Acquire)
}

pub struct RequestLogLifecycle {
    reservation: crate::db_cache::RequestLogReservation,
    terminal_scheduled: AtomicBool,
    tracker_completed: AtomicBool,
    tracker: TaskTracker,
}

impl RequestLogLifecycle {
    pub(crate) fn new(
        reservation: crate::db_cache::RequestLogReservation,
        tracker: TaskTracker,
    ) -> Self {
        tracker.register();
        Self {
            reservation,
            terminal_scheduled: AtomicBool::new(false),
            tracker_completed: AtomicBool::new(false),
            tracker,
        }
    }

    pub(crate) fn settlement_id(&self) -> &str {
        self.reservation.settlement_id()
    }

    pub(crate) fn try_schedule_terminal(&self) -> Option<crate::db_cache::RequestLogReservation> {
        self.terminal_scheduled
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| self.reservation.clone())
    }

    pub(crate) fn complete_terminal_task(&self) {
        if !self.tracker_completed.swap(true, Ordering::AcqRel) {
            self.tracker.complete();
        }
    }
}

impl Drop for RequestLogLifecycle {
    fn drop(&mut self) {
        if !self.tracker_completed.swap(true, Ordering::AcqRel) {
            self.tracker.complete();
        }
    }
}

pub struct DbServices {
    pub db_pool: DbPool,
    pub user_store: UserStore,
    pub settings_store: SettingsStore,
    pub model_price_store: crate::model_price_store::ModelPriceStore,
}

#[derive(Clone)]
pub struct AppState {
    pub runtime: Arc<RuntimeConfig>,
    /// Process start instant, captured once when this state is built.
    pub started_at: jiff::Timestamp,
    pub gateway: Gateway,
    pub(crate) pricing: host::SharedPricing,
    pub http: reqwest::Client,
    pub node: Arc<NodeSettings>,
    pub db: Arc<DbServices>,
    /// Present on replicas; drives the metering shipment pipeline.
    pub metering: Option<Arc<crate::replica::metering::ReplicaMetering>>,
    /// SHA-256 digest of MONOIZE_REPLICA_TOKEN on primaries with ingest enabled.
    pub metering_token_digest: Option<[u8; 32]>,
    /// Process-local replica heartbeats observed on the primary ingest path.
    pub replica_heartbeats: Arc<DashMap<String, crate::replica::metering::ReplicaHeartbeatRecord>>,
    pub monoize_store: MonoizeRoutingStore,
    pub settings_update_lock: Arc<Mutex<()>>,
    pub model_capability_store: Arc<ModelCapabilityStore>,
    pub model_registry_store: ModelRegistryStore,
    pub cap_verifier: CapVerifier,
    pub(crate) oauth_flows: Arc<crate::dashboard_handlers::oauth::Flows>,
    pub(crate) passkey_challenges: Arc<crate::dashboard_handlers::passkeys::Challenges>,
    pub custom_transform_store: CustomTransformStore,
    pub log_broadcast: tokio::sync::broadcast::Sender<Vec<InsertRequestLog>>,
    pub announcement_changes: tokio::sync::watch::Sender<()>,
    pub(crate) available_update: tokio::sync::watch::Sender<Option<String>>,
    pub(crate) update_settings_changed: Arc<tokio::sync::Notify>,
    pub pending_request_logs: Arc<DashMap<String, InsertRequestLog>>,
    pub sse_connections: Arc<DashMap<String, Arc<AtomicUsize>>>,
    pub request_capture: RequestCaptureStore,
    pub trusted_proxies: TrustedProxyConfig,
}

impl AppState {
    pub fn full_db(&self) -> &DbServices {
        &self.db
    }
}

mod account_balance;
mod active_probe;
mod config;
pub(crate) mod host;
pub(crate) mod options;
mod routing;
pub(crate) mod startup;

pub use config::RuntimeConfig;
pub(crate) use config::runtime_config_from_settings;
#[cfg(embed_frontend)]
pub(crate) use routing::CspNonce;
pub use routing::build_app;
pub use startup::{load_server, load_state, load_state_with_runtime};

impl AppState {
    pub async fn apply_options(
        &mut self,
        old: &monoize_core::runtime_settings::Options,
        next: &monoize_core::runtime_settings::Options,
    ) -> Result<(), String> {
        let node = options::node(next)?;
        let proxies = TrustedProxyConfig::parse(&next.trusted_proxy_cidrs)?;
        if old.cap_api_endpoint != next.cap_api_endpoint
            || old.cap_secret_key != next.cap_secret_key
        {
            self.cap_verifier = options::captcha(next)?;
        }
        self.gateway
            .update_resources(old, next, node.upstream_proxy_url.as_deref())
            .await?;
        if old.upstream_proxy_url != next.upstream_proxy_url {
            self.http = self.gateway.http_clients.global_client();
        }
        self.trusted_proxies = proxies;
        self.metering_token_digest = if node.is_replica() {
            None
        } else {
            node.replica_token
                .as_deref()
                .map(crate::replica::metering::sha256_hex_lower)
        };
        self.node = Arc::new(node.clone());
        let runtime = Arc::make_mut(&mut self.runtime);
        runtime.node = node;
        runtime.metrics_path.clone_from(&next.metrics_path);
        Ok(())
    }
}

/// Durable writers and node roles must finish before a replacement starts.
pub fn needs_drain(
    current: &monoize_core::runtime_settings::Options,
    next: &monoize_core::runtime_settings::Options,
) -> bool {
    current.resources().workers != next.resources().workers
        || current.node_role != next.node_role
        || current.request_log_spool_dir != next.request_log_spool_dir
        || (current.node_role == "replica"
            && (current.replica_id != next.replica_id
                || current.replica_token != next.replica_token
                || current.primary_internal_url != next.primary_internal_url
                || current.replica_metering_spool_dir != next.replica_metering_spool_dir
                || current.replica_metering_spool_max_bytes
                    != next.replica_metering_spool_max_bytes
                || current.metering_ship_batch_max_entries != next.metering_ship_batch_max_entries
                || current.metering_ship_interval_seconds != next.metering_ship_interval_seconds))
}
