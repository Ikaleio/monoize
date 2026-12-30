//! State shared by the forwarding endpoints, independent of the process serving them.
pub mod host;
mod pools;
pub mod router;
pub mod server;
pub mod tasks;

use tasks::TaskTracker;

use crate::capture::{Capture, CaptureDownstreamProtocol, Recorder};
use crate::error::{AppError, AppResult};
use crate::http_clients::HttpClients;
use crate::image_transform_cache::ImageTransformCache;
use crate::monoize_routing::{ChannelAffinityCache, ChannelHealthState, MonoizeRuntimeConfig};
use crate::transforms::Scripts;
use dashmap::DashMap;
use host::{Capabilities, Host, Routes, Session};
use metrics_exporter_prometheus::PrometheusHandle;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use tokio::sync::{Mutex, OnceCell};
use tokio::time::sleep;

/// Whether this host runs recovery probes for every supported route or only
/// for explicitly configured ones. Replicas do not schedule probes.
#[derive(Clone, Copy)]
pub enum ActiveProbes {
    All,
    Configured,
    Off,
}

pub struct GatewayInputs {
    pub host: Arc<dyn Host>,
    pub routes: Arc<dyn Routes>,
    pub capabilities: Arc<dyn Capabilities>,
    pub runtime: Arc<tokio::sync::RwLock<Arc<MonoizeRuntimeConfig>>>,
    pub http_clients: HttpClients,
    pub image_transform_cache: Arc<ImageTransformCache>,
    pub capture: Option<Arc<dyn Capture>>,
    pub active_probes: ActiveProbes,
    pub metrics: PrometheusHandle,
    pub shutdown: Arc<AtomicBool>,
    pub tasks: TaskTracker,
}

/// The gateway pins request-local policy while keeping live channel health shared.
#[derive(Clone)]
pub struct Gateway {
    pub(crate) host: Arc<dyn Host>,
    pub(crate) routes: Arc<dyn Routes>,
    pub(crate) capabilities: Arc<dyn Capabilities>,
    pub(crate) capture: Option<Arc<dyn Capture>>,
    pub(crate) active_probes: ActiveProbes,
    pub tasks: TaskTracker,
    pub http_clients: HttpClients,
    pub metrics: PrometheusHandle,
    pub background_shutdown: Arc<AtomicBool>,
    pub image_transform_cache: Arc<ImageTransformCache>,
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
    /// Process-local WS capability detections for read-only routing sources.
    pub websocket_supported_overlay: Arc<DashMap<String, bool>>,
    pub(crate) urp_pool: Arc<crate::upstream_websocket::native::Pool>,
    pub(crate) responses_pool: Arc<crate::upstream_websocket::WsPool>,
    responses_pool_refresh: Arc<Mutex<()>>,
}

pub(crate) struct RequestConfig {
    pub runtime: Arc<MonoizeRuntimeConfig>,
    pub client_wire: Option<Arc<crate::handlers::routing::ClientWire>>,
    pub routing_revision: u64,
    pub affinity_generation: u64,
    custom_transforms: Option<Arc<dyn Scripts>>,
    // Delay DB-backed lookups until after admission. Image preflight and
    // dispatch must share the same catalogs even when the store invalidates.
    routing: OnceCell<Arc<crate::monoize_routing::RoutingCatalog>>,
    pinned: AtomicBool,
    pub capabilities: OnceCell<Arc<crate::urp::capabilities::CapabilityCatalog>>,
    pub session: Arc<dyn Session>,
}

impl RequestConfig {
    /// Global model redirects are fleet-wide routing rewrites; ignore them on a
    /// pinned channel so they cannot hide or redirect away from the channel under test.
    pub(crate) fn global_model_redirects(
        &self,
    ) -> &[crate::monoize_routing::redirects::CompiledModelRedirectRule] {
        if self.pinned.load(Ordering::Relaxed) {
            &[]
        } else {
            &self.runtime.compiled_global_model_redirects
        }
    }
}

impl Gateway {
    pub async fn new(inputs: GatewayInputs) -> Self {
        inputs
            .http_clients
            .set_ssrf_policy(inputs.runtime.read().await.ssrf_policy.clone());
        Self {
            host: inputs.host,
            routes: inputs.routes,
            capabilities: inputs.capabilities,
            monoize_runtime: inputs.runtime,
            http_clients: inputs.http_clients,
            image_transform_cache: inputs.image_transform_cache,
            capture: inputs.capture,
            active_probes: inputs.active_probes,
            metrics: inputs.metrics,
            background_shutdown: inputs.shutdown,
            tasks: inputs.tasks,
            client_wire: None,
            request_config: None,
            channel_health: Arc::default(),
            response_history: Arc::default(),
            channel_affinity: Arc::default(),
            affinity_generation: Arc::default(),
            routing_config_revision: Arc::default(),
            websocket_supported_overlay: Arc::default(),
            urp_pool: Arc::default(),
            responses_pool: Arc::default(),
            responses_pool_refresh: Arc::default(),
        }
    }

    pub async fn update_resources(
        &mut self,
        old: &crate::runtime_settings::Options,
        next: &crate::runtime_settings::Options,
        proxy: Option<&str>,
    ) -> Result<(), String> {
        let cache = if old.image_transform_cache_dir != next.image_transform_cache_dir
            || old.storage != next.storage
        {
            ImageTransformCache::configured(next).await?
        } else {
            self.image_transform_cache.updated(next)
        };
        let proxy_changed = old.upstream_proxy_url != next.upstream_proxy_url;
        if proxy_changed {
            self.http_clients.replace_global(proxy)?;
            if let Some(url) = proxy {
                crate::error_sanitize::register_configured_url(url);
            }
        }
        self.image_transform_cache = Arc::new(cache);
        let limits_changed = pools::limits_changed(old, next);
        if limits_changed || proxy_changed {
            self.reconcile_responses_ws_pool(limits_changed).await;
        }
        Ok(())
    }

    /// Discard connections when the host finishes draining active requests.
    pub fn invalidate_responses_pool(&self) {
        self.responses_pool.invalidate();
    }

    pub async fn start(&self) {
        crate::resources::memory::monitor(self.background_shutdown.clone());
        spawn_affinity_cleanup(
            self.channel_affinity.clone(),
            self.response_history.clone(),
            self.http_clients.clone(),
            self.background_shutdown.clone(),
        );
        spawn_suspend_resume_watcher(self.clone());
        self.refresh_responses_ws_pool().await;
    }

    pub(crate) async fn start_wire_capture(
        &self,
        auth: &crate::auth::AuthResult,
        request_id: Option<&str>,
        protocol: CaptureDownstreamProtocol,
        is_stream: bool,
    ) -> Option<Recorder> {
        let capture = self.capture.as_ref()?;
        if !auth.request_capture_mode.is_on() {
            return None;
        }
        capture.record(auth, request_id, protocol, is_stream).await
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
            custom_transforms: self.host.scripts(),
            routing: OnceCell::new(),
            pinned: AtomicBool::new(false),
            capabilities: OnceCell::new(),
            session: self.host.clone().session(),
        }));
        drop(runtime);
        self
    }

    pub(crate) fn request_config(&self) -> &Arc<RequestConfig> {
        self.request_config
            .as_ref()
            .expect("forwarding requires a request or turn snapshot")
    }

    pub(crate) async fn pin_channel(
        &self,
        id: &str,
        groups: &mut Option<Vec<String>>,
    ) -> AppResult<()> {
        let unsupported = || {
            AppError::new(
                axum::http::StatusCode::BAD_REQUEST,
                "playground_channel_unsupported",
                "this request cannot pin a Channel",
            )
        };
        let config = self.request_config.as_ref().ok_or_else(unsupported)?;
        let catalog = self
            .routes
            .pinned_catalog(id)
            .await
            .map_err(|error| {
                tracing::error!(%error, "could not load pinned routing catalog");
                AppError::new(
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    "provider_store_error",
                    "model routing is unavailable",
                )
            })?
            .ok_or_else(|| {
                AppError::new(
                    axum::http::StatusCode::NOT_FOUND,
                    "channel_not_found",
                    "Channel not found",
                )
            })?;
        // Keep Auto's group order for billing, except when this route has no billing group.
        if !catalog.has_eligible_provider(groups) {
            *groups = None;
        }
        config
            .routing
            .set(Arc::new(catalog))
            .map_err(|_| unsupported())?;
        config.pinned.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub(crate) async fn request_routes(
        &self,
    ) -> Result<&crate::monoize_routing::RoutingCatalog, String> {
        self.request_config()
            .routing
            .get_or_try_init(|| self.routes.catalog())
            .await
            .map(Arc::as_ref)
    }

    pub(crate) fn transform_snapshot(&self) -> Option<Arc<dyn Scripts>> {
        match &self.request_config {
            Some(config) => config.custom_transforms.clone(),
            None => self.host.scripts(),
        }
    }
}

impl Gateway {
    pub(crate) fn lock_health(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, ChannelHealthState>> {
        let started = std::time::Instant::now();
        let guard = self.channel_health.lock().unwrap();
        metrics::histogram!("monoize_health_lock_seconds").record(started.elapsed().as_secs_f64());
        guard
    }

    pub(crate) fn lock_affinity(&self) -> std::sync::MutexGuard<'_, ChannelAffinityCache> {
        let started = std::time::Instant::now();
        let guard = self.channel_affinity.lock().unwrap();
        metrics::histogram!("monoize_affinity_lock_seconds")
            .record(started.elapsed().as_secs_f64());
        guard
    }

    /// The primary settings writer and replica epoch poller each serialize
    /// publications. No request can observe the new settings with old fences.
    pub async fn publish_runtime(
        &self,
        next: MonoizeRuntimeConfig,
        routing_changed: bool,
        publish_host_policy: impl FnOnce(),
    ) {
        let old = self.monoize_runtime.read().await.clone();
        let reset_affinity = old.affinity_enabled != next.affinity_enabled
            || old.affinity_idle_ttl_seconds != next.affinity_idle_ttl_seconds
            || old.affinity_failback_mode != next.affinity_failback_mode
            || old.affinity_failback_delay_seconds != next.affinity_failback_delay_seconds;
        let reset_health = old.passive_failure_count_threshold
            != next.passive_failure_count_threshold
            || old.passive_cooldown_seconds != next.passive_cooldown_seconds
            || old.passive_window_seconds != next.passive_window_seconds
            || old.passive_rate_limit_cooldown_seconds != next.passive_rate_limit_cooldown_seconds
            || old.honor_rate_limit != next.honor_rate_limit
            || old.active_interval_seconds != next.active_interval_seconds
            || old.active_success_threshold != next.active_success_threshold
            || old.active_probe_model != next.active_probe_model
            || old.active_probe_stream != next.active_probe_stream
            || old.failure_classification_rules != next.failure_classification_rules;
        let refresh_ws = routing_changed || old.responses_ws_changed(&next);
        self.http_clients.set_ssrf_policy(next.ssrf_policy.clone());
        let next = Arc::new(next);
        {
            // Acquire the async guard first. Publish both revisions and the
            // new runtime under the affected cache locks without yielding.
            let mut runtime = self.monoize_runtime.write().await;
            let mut health = if reset_health {
                Some(self.channel_health.lock().unwrap())
            } else {
                None
            };
            let mut affinity = if reset_affinity {
                Some(self.channel_affinity.lock().unwrap())
            } else {
                None
            };
            if let Some(health) = health.as_mut() {
                self.routing_config_revision.fetch_add(1, Ordering::AcqRel);
                health.clear();
            }
            if let Some(affinity) = affinity.as_mut() {
                self.affinity_generation.fetch_add(1, Ordering::AcqRel);
                affinity.clear();
            }
            publish_host_policy();
            *runtime = next;
        }
        drop(old);
        if refresh_ws {
            self.refresh_responses_ws_pool().await;
        }
    }
}

fn spawn_suspend_resume_watcher(state: Gateway) {
    use std::time::{Duration, Instant, SystemTime};

    tokio::spawn(async move {
        let mut wall = SystemTime::now();
        let mut mono = Instant::now();
        loop {
            sleep(Duration::from_secs(3)).await;
            if state.background_shutdown.load(Ordering::Acquire) {
                break;
            }
            let next_wall = SystemTime::now();
            let next_mono = Instant::now();
            let wall_delta = next_wall.duration_since(wall).unwrap_or_default();
            let mono_delta = next_mono.duration_since(mono);
            wall = next_wall;
            mono = next_mono;
            if wall_delta > mono_delta + Duration::from_secs(10) {
                tracing::info!(
                    slept_secs = (wall_delta - mono_delta).as_secs(),
                    "system suspend/resume detected; recycling upstream connection pools"
                );
                let _ = state.http_clients.reset_pools();
                state.reconcile_responses_ws_pool(true).await;
            }
        }
    });
}

fn spawn_affinity_cleanup(
    affinity: Arc<std::sync::Mutex<ChannelAffinityCache>>,
    history: Arc<std::sync::Mutex<crate::handlers::responses_history::ResponseHistoryStore>>,
    http_clients: HttpClients,
    shutdown: Arc<AtomicBool>,
) {
    tokio::spawn(async move {
        loop {
            crate::runtime_settings::wait_interval(
                crate::monoize_routing::channel_affinity_cleanup_interval,
            )
            .await;
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            let now = jiff::Timestamp::now().as_second();
            crate::monoize_routing::cleanup_channel_affinity(&mut affinity.lock().unwrap(), now);
            history.lock().unwrap().cleanup();
            http_clients.retire_idle_clients();
        }
    });
}

/// A process can install only one global recorder, shared by all its gateways.
pub static METRICS: LazyLock<AppResult<PrometheusHandle>> = LazyLock::new(|| {
    metrics_exporter_prometheus::PrometheusBuilder::new()
        .install_recorder()
        .map_err(|err| {
            AppError::new(
                axum::http::StatusCode::BAD_REQUEST,
                "metrics_init_failed",
                err.to_string(),
            )
        })
});
