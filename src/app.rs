use crate::auth::AuthState;
use crate::captcha::CapVerifier;
use crate::client_ip::TrustedProxyConfig;
use crate::custom_transforms::CustomTransformStore;
use crate::db::DbPool;
use crate::error::{AppError, AppResult};
use crate::exact_decimal::Multiplier;
use crate::image_transform_cache::ImageTransformCache;
use crate::model_capability_store::ModelCapabilityStore;
use crate::model_registry_store::ModelRegistryStore;
use crate::monoize_routing::{
    ChannelAffinityCache, ChannelHealthState, MonoizeChannel, MonoizeProvider, MonoizeProviderType,
    MonoizeRoutingStore, MonoizeRuntimeConfig, ResponsesOptions, ResponsesTransport,
};
use crate::node_config::{HttpClients, NodeRole, NodeSettings};
use crate::request_capture::RequestCaptureStore;
use crate::settings::SettingsStore;
use crate::users::{InsertRequestLog, UserRole, UserStore};
use axum::Router;
use axum::body::Body;
use axum::extract::DefaultBodyLimit;
use axum::http::{Request, header};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use dashmap::DashMap;
use metrics_exporter_prometheus::PrometheusHandle;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};
use tokio::sync::{Mutex, OnceCell};
use tokio::time::sleep;

use tower_http::cors::CorsLayer;
use tower_http::request_id::{
    MakeRequestUuid, PropagateRequestIdLayer, RequestId, SetRequestIdLayer,
};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

#[derive(Clone, Default)]
pub struct RequestLogTaskTracker {
    inner: Arc<RequestLogTaskTrackerInner>,
}

#[derive(Default)]
struct RequestLogTaskTrackerInner {
    active: AtomicUsize,
    idle: tokio::sync::Notify,
}

impl RequestLogTaskTracker {
    pub(crate) fn register(&self) {
        self.inner.active.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn complete(&self) {
        match self
            .inner
            .active
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
        {
            Ok(1) => self.inner.idle.notify_waiters(),
            Err(_) => tracing::error!("request-log terminal task tracker underflow"),
            _ => {}
        }
    }

    pub fn active_count(&self) -> usize {
        self.inner.active.load(Ordering::Acquire)
    }

    pub async fn wait_for_idle(&self) {
        loop {
            // Subscribe before reading the count so the last completion cannot race us.
            let idle = self.inner.idle.notified();
            if self.active_count() == 0 {
                return;
            }
            idle.await;
        }
    }
}

static LEGACY_BARE_STARTUP: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Marks that Full Monoize was started without the explicit `serve` subcommand.
pub fn mark_legacy_bare_startup() {
    LEGACY_BARE_STARTUP.store(true, std::sync::atomic::Ordering::Release);
}

pub fn is_legacy_bare_startup() -> bool {
    LEGACY_BARE_STARTUP.load(std::sync::atomic::Ordering::Acquire)
}

pub(crate) struct RequestLogTaskRegistration {
    tracker: RequestLogTaskTracker,
}

impl RequestLogTaskRegistration {
    pub(crate) fn new(tracker: RequestLogTaskTracker) -> Self {
        tracker.register();
        Self { tracker }
    }
}

impl Drop for RequestLogTaskRegistration {
    fn drop(&mut self) {
        self.tracker.complete();
    }
}

pub struct RequestLogLifecycle {
    reservation: crate::db_cache::RequestLogReservation,
    terminal_scheduled: AtomicBool,
    tracker_completed: AtomicBool,
    tracker: RequestLogTaskTracker,
}

impl RequestLogLifecycle {
    pub(crate) fn new(
        reservation: crate::db_cache::RequestLogReservation,
        tracker: RequestLogTaskTracker,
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
    pub auth: AuthState,
    pub http: reqwest::Client,
    pub http_clients: HttpClients,
    pub node: Arc<NodeSettings>,
    pub db: Option<Arc<DbServices>>,
    pub lite: Option<Arc<dyn crate::auth::LiteGateway>>,
    /// Present on replicas; drives the metering shipment pipeline.
    pub metering: Option<Arc<crate::replica::metering::ReplicaMetering>>,
    /// SHA-256 digest of MONOIZE_REPLICA_TOKEN on primaries with ingest enabled.
    pub metering_token_digest: Option<[u8; 32]>,
    /// Process-local replica heartbeats observed on the primary ingest path.
    pub replica_heartbeats: Arc<DashMap<String, crate::replica::metering::ReplicaHeartbeatRecord>>,
    pub metrics: PrometheusHandle,
    pub monoize_store: MonoizeRoutingStore,
    pub monoize_runtime: Arc<tokio::sync::RwLock<Arc<MonoizeRuntimeConfig>>>,
    pub(crate) client_wire: Option<Arc<crate::handlers::routing::ClientWire>>,
    request_config: Option<Arc<RequestConfig>>,
    // These short critical sections never suspend. FIFO async handoffs
    // otherwise block even successful first frames behind route lookups.
    pub channel_health: Arc<std::sync::Mutex<HashMap<String, ChannelHealthState>>>,
    pub(crate) response_history:
        Arc<std::sync::Mutex<crate::handlers::responses_history::ResponseHistoryStore>>,
    pub channel_affinity: Arc<std::sync::Mutex<ChannelAffinityCache>>,
    pub(crate) affinity_generation: Arc<AtomicU64>,
    pub routing_config_revision: Arc<AtomicU64>,
    /// Process-local WS capability detections for Lite and read-only replicas.
    pub websocket_supported_overlay: Arc<DashMap<String, bool>>,
    pub(crate) urp_pool: Arc<crate::upstream_websocket::native::Pool>,
    pub(crate) responses_pool: Arc<crate::upstream_websocket::WsPool>,
    responses_pool_refresh: Arc<Mutex<()>>,
    pub settings_update_lock: Arc<Mutex<()>>,
    pub model_capability_store: Arc<ModelCapabilityStore>,
    pub model_registry_store: ModelRegistryStore,
    pub cap_verifier: CapVerifier,
    pub(crate) passkey_challenges: Arc<crate::dashboard_handlers::passkeys::Challenges>,
    pub custom_transform_store: CustomTransformStore,
    pub log_broadcast: tokio::sync::broadcast::Sender<Vec<InsertRequestLog>>,
    pub announcement_changes: tokio::sync::watch::Sender<()>,
    pub pending_request_logs: Arc<DashMap<String, InsertRequestLog>>,
    pub request_log_admissions: Arc<DashMap<String, Arc<RequestLogLifecycle>>>,
    pub request_log_tasks: RequestLogTaskTracker,
    pub background_shutdown: Arc<AtomicBool>,
    pub sse_connections: Arc<DashMap<String, Arc<AtomicUsize>>>,
    pub image_transform_cache: Arc<ImageTransformCache>,
    pub request_capture: RequestCaptureStore,
    pub trusted_proxies: TrustedProxyConfig,
}

#[derive(Default)]
pub(crate) struct RequestConfig {
    pub runtime: Arc<MonoizeRuntimeConfig>,
    pub client_wire: Option<Arc<crate::handlers::routing::ClientWire>>,
    pub routing_revision: u64,
    pub affinity_generation: u64,
    custom_transforms: Arc<crate::custom_transforms::CustomTransformSnapshot>,
    // Delay DB-backed lookups until after admission. Image preflight and
    // dispatch must share the same catalogs even when the store invalidates.
    routing: OnceCell<Arc<crate::monoize_routing::RoutingCatalog>>,
    pub capabilities: OnceCell<Arc<crate::urp::capabilities::CapabilityCatalog>>,
    pub prices: OnceCell<crate::model_price_store::PriceSnapshot>,
    pub group_ratios: OnceCell<Arc<HashMap<String, String>>>,
}

impl AppState {
    pub fn is_lite(&self) -> bool {
        self.lite.is_some()
    }

    pub fn full_db(&self) -> &DbServices {
        self.db
            .as_deref()
            .expect("database services required on full-mode path")
    }

    pub(crate) async fn group_billing_ratios(
        &self,
    ) -> Result<Arc<HashMap<String, String>>, String> {
        static EMPTY: LazyLock<Arc<HashMap<String, String>>> = LazyLock::new(Default::default);
        match &self.db {
            Some(db) => db.user_store.group_billing_ratios().await,
            None => Ok(Arc::clone(&EMPTY)),
        }
    }

    /// Pin settings and their writeback fences together. Authentication, capture
    /// permissions, and the live breaker map still use the shared services.
    pub(crate) async fn for_request(mut self) -> Self {
        let runtime = self.monoize_runtime.read().await;
        self.request_config = Some(Arc::new(RequestConfig {
            runtime: Arc::clone(&runtime),
            client_wire: self.client_wire.take(),
            routing_revision: self.routing_config_revision.load(Ordering::Acquire),
            affinity_generation: self.affinity_generation.load(Ordering::Acquire),
            custom_transforms: self.custom_transform_store.snapshot(),
            routing: OnceCell::new(),
            capabilities: OnceCell::new(),
            prices: OnceCell::new(),
            group_ratios: OnceCell::new(),
        }));
        drop(runtime);
        self
    }

    pub(crate) fn request_config(&self) -> &Arc<RequestConfig> {
        self.request_config
            .as_ref()
            .expect("forwarding requires a request or turn snapshot")
    }

    pub(crate) async fn request_routes(
        &self,
    ) -> Result<&crate::monoize_routing::RoutingCatalog, String> {
        self.request_config()
            .routing
            .get_or_try_init(|| self.monoize_store.routing_catalog())
            .await
            .map(Arc::as_ref)
    }

    pub(crate) fn transform_snapshot(
        &self,
    ) -> Arc<crate::custom_transforms::CustomTransformSnapshot> {
        match &self.request_config {
            Some(config) => config.custom_transforms.clone(),
            None => self.custom_transform_store.snapshot(),
        }
    }

    pub fn with_node_role(self, role: NodeRole) -> Self {
        let mut node = (*self.node).clone();
        node.role = role;
        Self {
            node: Arc::new(node),
            ..self
        }
    }
}

mod active_probe;
mod config;
mod routing;
pub(crate) mod startup;

pub use config::RuntimeConfig;
pub(crate) use config::runtime_config_from_settings;
#[cfg(embed_frontend)]
pub(crate) use routing::CspNonce;
pub use routing::build_app;
pub use startup::{
    LiteStateInputs, build_lite_state, load_server, load_state, load_state_with_runtime,
};

impl AppState {
    /// Reconcile the complete set of physical WS routes, including zero-floor
    /// routes that may still have active continuations.
    pub async fn refresh_responses_ws_pool(&self) {
        self.reconcile_responses_ws_pool(false).await;
    }

    async fn reconcile_responses_ws_pool(&self, limits_changed: bool) {
        // Serialize snapshot reads with publication so two simultaneous edits
        // cannot reinstall targets from an older snapshot.
        let _refresh = self.responses_pool_refresh.lock().await;
        if limits_changed {
            self.responses_pool.invalidate();
        }
        let providers = match self.monoize_store.list_providers().await {
            Ok(providers) => providers,
            Err(error) => {
                tracing::warn!(%error, "failed to load configured upstream hosts and WS targets");
                return;
            }
        };
        let proxy = self.http_clients.global_proxy_url();
        startup::register_upstream_hosts(proxy.as_deref(), &providers);
        if self.background_shutdown.load(Ordering::Acquire) {
            return;
        }
        let runtime = self.monoize_runtime.read().await.clone();
        self.urp_pool
            .reconcile(&providers, &runtime, proxy.as_deref(), limits_changed);
        let mut targets = Vec::new();
        for provider in providers.iter().filter(|provider| provider.enabled) {
            self.prewarm_responses_channels(provider, &runtime, proxy.as_deref(), &mut targets);
        }
        self.responses_pool.reconcile_channels(targets);
    }

    fn prewarm_responses_channels(
        &self,
        provider: &MonoizeProvider,
        runtime: &MonoizeRuntimeConfig,
        global_proxy: Option<&str>,
        targets: &mut Vec<crate::upstream_websocket::UpstreamWsTarget>,
    ) {
        use crate::handlers::routing::{
            effective_websocket_supported, resolve_static_ws_extra_headers,
        };
        use crate::upstream_websocket::UpstreamWsTarget;

        for channel in &provider.channels {
            if !channel.enabled
                || channel.weight <= 0
                || !channel.has_any_models()
                || channel.forward_client_key
                || channel.api_key.trim().is_empty()
                || effective_websocket_supported(self, channel) == Some(false)
            {
                continue;
            }
            let (headers, has_dynamic_auth) =
                resolve_static_ws_extra_headers(channel.extra_headers.as_ref(), &channel.api_key);
            for mut options in responses_routes(channel) {
                if has_dynamic_auth {
                    options.min_warm_connections = 0;
                }
                let headers = headers.clone();
                let proxy = channel
                    .proxy_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|url| !url.is_empty())
                    .or(global_proxy)
                    .map(str::to_owned);
                targets.push(UpstreamWsTarget {
                    pool: self.responses_pool.clone(),
                    options,
                    identity: None,
                    policy: Default::default(),
                    provider_id: provider.id.clone(),
                    base_url: channel.base_url.clone(),
                    static_base_url: channel.base_url.clone(),
                    static_headers: headers.clone(),
                    headers,
                    proxy,
                    timeout_ms: runtime.request_timeout(provider),
                    channel_id: channel.id.clone(),
                    upstream_model: String::new(),
                });
            }
        }
    }

    /// Rebuild only node-bound dependencies. Shared authentication, billing,
    /// connections and the running requests continue to own their old handles.
    pub async fn apply_options(
        &mut self,
        old: &crate::runtime_settings::Options,
        next: &crate::runtime_settings::Options,
    ) -> Result<(), String> {
        let node = next.node()?;
        let proxies = TrustedProxyConfig::parse(&next.trusted_proxy_cidrs)?;
        let cache = if old.image_transform_cache_dir != next.image_transform_cache_dir
            || old.storage != next.storage
        {
            ImageTransformCache::configured(next).await?
        } else {
            self.image_transform_cache.updated(next)
        };
        if old.cap_api_endpoint != next.cap_api_endpoint
            || old.cap_secret_key != next.cap_secret_key
        {
            self.cap_verifier = next.captcha()?;
        }
        let proxy_changed = old.upstream_proxy_url != next.upstream_proxy_url;
        if proxy_changed {
            self.http_clients
                .replace_global(node.upstream_proxy_url.as_deref())?;
            self.http = self.http_clients.global_client();
            if let Some(url) = node.upstream_proxy_url.as_deref() {
                crate::error_sanitize::register_configured_url(url);
            }
        }
        self.image_transform_cache = Arc::new(cache);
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
        let limits_changed = ws_limits_changed(old, next);
        if limits_changed || proxy_changed {
            self.reconcile_responses_ws_pool(limits_changed).await;
        }
        Ok(())
    }
}

fn responses_routes(channel: &MonoizeChannel) -> Vec<ResponsesOptions> {
    // Endpoint, credentials, proxy and timeout are fixed within a Channel.
    // Dialect, transport and multiplex distinguish its WS pool routes; Codex
    // routes carry warm_floor() == 0 so they enroll in active_routes without
    // prewarming idle spares.
    let mut routes: Vec<ResponsesOptions> = Vec::new();
    let models = channel
        .models
        .keys()
        .map(String::as_str)
        .chain(channel.wildcard_models.iter().map(|(pat, _)| pat.as_str()));
    for model in models {
        add_responses_route(&mut routes, channel, model);
    }
    routes
}

fn add_responses_route(routes: &mut Vec<ResponsesOptions>, channel: &MonoizeChannel, model: &str) {
    let (api, _, mut options) = channel.effective_api_type(model);
    if api != MonoizeProviderType::Responses || options.transport == ResponsesTransport::Http {
        return;
    }
    options.min_warm_connections = options.min_warm_connections.min(256);
    if let Some(route) = routes.iter_mut().find(|route| {
        route.dialect == options.dialect
            && route.transport == options.transport
            && route.multiplex == options.multiplex
    }) {
        route.min_warm_connections = route.min_warm_connections.max(options.min_warm_connections);
    } else {
        routes.push(options);
    }
}

fn ws_limits_changed(
    old: &crate::runtime_settings::Options,
    next: &crate::runtime_settings::Options,
) -> bool {
    old.responses_ws_message_max_bytes != next.responses_ws_message_max_bytes
        || old.responses_ws_connection_max_bytes != next.responses_ws_connection_max_bytes
        || old.responses_ws_history_max_bytes != next.responses_ws_history_max_bytes
        || old.responses_ws_history_max_items != next.responses_ws_history_max_items
        || old.responses_ws_max_turns != next.responses_ws_max_turns
        || old.responses_ws_max_age_secs != next.responses_ws_max_age_secs
        || old.responses_ws_sse_frame_max_bytes != next.responses_ws_sse_frame_max_bytes
        || old.responses_ws_sse_buffer_max_bytes != next.responses_ws_sse_buffer_max_bytes
        || old.responses_ws_queue_max_bytes != next.responses_ws_queue_max_bytes
        || old.responses_ws_shared_queue_max_bytes != next.responses_ws_shared_queue_max_bytes
        || old.responses_ws_prefix_index_max_bytes != next.responses_ws_prefix_index_max_bytes
        || old.responses_pool_max_idle != next.responses_pool_max_idle
        || old.responses_pool_channel_connections != next.responses_pool_channel_connections
        || old.responses_pool_spares_per_route != next.responses_pool_spares_per_route
        || old.responses_pool_spare_ttl_secs != next.responses_pool_spare_ttl_secs
        || old.responses_pool_session_ttl_secs != next.responses_pool_session_ttl_secs
        || old.responses_pool_max_age_secs != next.responses_pool_max_age_secs
}
