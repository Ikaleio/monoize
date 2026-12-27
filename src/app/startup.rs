use super::active_probe::ensure_active_probe_system_user;
use super::active_probe::scheduler::ActiveProbeScheduler;
use super::*;

pub async fn load_state() -> AppResult<AppState> {
    let runtime =
        RuntimeConfig::from_env().map_err(|(code, detail)| startup_error(code, detail))?;
    load(runtime, true).await
}

/// Every startup failure is reported as a 400 `AppError` carrying a stable code.
fn startup_error(code: &str, detail: impl std::fmt::Display) -> AppError {
    AppError::new(
        axum::http::StatusCode::BAD_REQUEST,
        code,
        detail.to_string(),
    )
}

pub async fn load_state_with_runtime(runtime: RuntimeConfig) -> AppResult<AppState> {
    load(runtime, false).await
}

struct GatewayServices {
    http_clients: HttpClients,
    trusted_proxies: TrustedProxyConfig,
    cap_verifier: CapVerifier,
    image_transform_cache: Arc<ImageTransformCache>,
    log_broadcast: tokio::sync::broadcast::Sender<Vec<InsertRequestLog>>,
    pending_request_logs: Arc<DashMap<String, InsertRequestLog>>,
    custom_transform_store: CustomTransformStore,
    monoize_store: MonoizeRoutingStore,
    model_capability_store: Arc<ModelCapabilityStore>,
    model_registry_store: ModelRegistryStore,
}

async fn init_full_services(
    env: BootstrappedEnv,
    runtime: &RuntimeConfig,
) -> AppResult<(DbServices, GatewayServices)> {
    let db = env.db;
    let is_replica = runtime.node.is_replica();
    let (log_broadcast, _) = tokio::sync::broadcast::channel::<Vec<InsertRequestLog>>(512);
    let custom_transform_store = CustomTransformStore::new(db.clone())
        .await
        .map_err(|err| startup_error("custom_transform_store_init_failed", err))?;
    let pending_request_logs = Arc::new(DashMap::new());
    let user_store = UserStore::new_for_role(
        db.clone(),
        log_broadcast.clone(),
        pending_request_logs.clone(),
        runtime.request_log_spool_dir.clone(),
        is_replica,
    )
    .await
    .map_err(|err| startup_error("user_store_init_failed", err))?
    .with_custom_transforms(custom_transform_store.snapshot_handle());
    let settings_store = if is_replica {
        SettingsStore::new_read_only(db.clone()).await
    } else {
        SettingsStore::new(db.clone()).await
    }
    .map_err(|err| startup_error("settings_store_init_failed", err))?;
    let monoize_store = if is_replica {
        MonoizeRoutingStore::new_read_only(db.clone()).await
    } else {
        MonoizeRoutingStore::new(db.clone()).await
    }
    .map_err(|err| startup_error("monoize_store_init_failed", err))?;
    let model_capability_store = Arc::new(ModelCapabilityStore::new(db.clone(), is_replica));
    let model_registry_store = ModelRegistryStore::new(db.clone())
        .await
        .map_err(|err| startup_error("model_registry_store_init_failed", err))?;
    let model_price_store = crate::model_price_store::ModelPriceStore::new(db.clone());
    let image_transform_cache = Arc::new(
        ImageTransformCache::configured(&env.options)
            .await
            .map_err(|err| startup_error("image_transform_cache_init_failed", err))?,
    );
    let db = DbServices {
        db_pool: db,
        user_store,
        settings_store,
        model_price_store,
    };
    let services = GatewayServices {
        http_clients: env.http_clients,
        trusted_proxies: env.trusted_proxies,
        cap_verifier: env.cap_verifier,
        image_transform_cache,
        log_broadcast,
        pending_request_logs,
        custom_transform_store,
        monoize_store,
        model_capability_store,
        model_registry_store,
    };
    Ok((db, services))
}

async fn finalize_startup_tasks(
    state: &AppState,
    is_replica: bool,
    active_probe_user_id: Option<String>,
    managed: bool,
) {
    crate::resources::memory::monitor(state.background_shutdown.clone());
    spawn_affinity_cleanup(
        state.channel_affinity.clone(),
        state.response_history.clone(),
        state.http_clients.clone(),
        state.background_shutdown.clone(),
    );
    spawn_suspend_resume_watcher(state.clone());
    state.refresh_responses_ws_pool().await;
    if is_replica {
        crate::replica::poll::spawn_config_epoch_poller(state.clone());
    }
    // PRP11: replicas never run the active-probe scheduler.
    if let Some(user_id) = active_probe_user_id {
        ActiveProbeScheduler {
            state: state.clone(),
            user_id,
            _task_registration: RequestLogTaskRegistration::new(state.request_log_tasks.clone()),
        }
        .spawn();
    }
    if managed && let Some(db) = &state.db {
        crate::runtime_settings::poll(db.db_pool.clone(), state.runtime.clone());
    }
}

struct BootstrappedEnv {
    db: DbPool,
    options: Arc<crate::runtime_settings::Options>,
    trusted_proxies: TrustedProxyConfig,
    cap_verifier: CapVerifier,
    http_clients: HttpClients,
}

async fn bootstrap_runtime_env(
    runtime: &mut RuntimeConfig,
    managed: bool,
) -> AppResult<BootstrappedEnv> {
    let db = DbPool::connect(&runtime.database_dsn)
        .await
        .map_err(|e| startup_error("database_init_failed", e))?;
    let initial = if managed {
        crate::runtime_settings::bootstrap(&db, runtime)
            .await
            .map_err(|e| startup_error("runtime_settings_invalid", e))?
    } else {
        None
    };
    let is_replica = runtime.node.is_replica();
    runtime
        .node
        .validate_for_dsn(&runtime.database_dsn)
        .map_err(|(code, detail)| startup_error(code, detail))?;
    initialize_database(&db, is_replica).await?;
    if let Some(o) = initial {
        crate::runtime_settings::seed(&db, runtime, o)
            .await
            .map_err(|e| startup_error("runtime_settings_init_failed", e))?;
    } else if managed && !is_replica {
        // The first read determines whether migrations are allowed. Read the
        // migrated profile before starting workers or accepting traffic.
        crate::runtime_settings::bootstrap(&db, runtime)
            .await
            .map_err(|e| startup_error("runtime_settings_invalid", e))?;
    }
    let options = crate::runtime_settings::current();
    let trusted_proxies = TrustedProxyConfig::parse(&options.trusted_proxy_cidrs)
        .map_err(|err| startup_error("trusted_proxy_config_invalid", err))?;
    let cap_verifier = options
        .captcha()
        .map_err(|err| startup_error("cap_config_invalid", err))?;
    let http_clients = HttpClients::new(runtime.node.upstream_proxy_url.as_deref())
        .map_err(|err| startup_error("http_client_init_failed", err))?;

    Ok(BootstrappedEnv {
        db,
        options,
        trusted_proxies,
        cap_verifier,
        http_clients,
    })
}

async fn load(mut runtime: RuntimeConfig, managed: bool) -> AppResult<AppState> {
    let env = bootstrap_runtime_env(&mut runtime, managed).await?;
    finish_load(runtime, managed, env).await
}

/// Resolve persisted worker settings before starting listeners or background jobs.
/// The first boot can require a different runtime after reading this node's row.
pub async fn load_server(workers: crate::resources::Workers) -> AppResult<Option<AppState>> {
    let mut runtime =
        RuntimeConfig::from_env().map_err(|(code, detail)| startup_error(code, detail))?;
    let env = bootstrap_runtime_env(&mut runtime, true).await?;
    if env.options.resources().workers != workers {
        return Ok(None);
    }
    finish_load(runtime, true, env).await.map(Some)
}

async fn finish_load(
    runtime: RuntimeConfig,
    managed: bool,
    env: BootstrappedEnv,
) -> AppResult<AppState> {
    let is_replica = runtime.node.is_replica();
    let (db, services) = init_full_services(env, &runtime).await?;
    let settings_snapshot = db
        .settings_store
        .get_all()
        .await
        .map_err(|err| startup_error("settings_store_init_failed", err))?;

    let runtime_snapshot = runtime_config_from_settings(&settings_snapshot);
    let active_probe_user_id = if is_replica {
        None
    } else {
        Some(ensure_active_probe_system_user(&db.user_store).await?)
    };
    let state = gateway_state(
        runtime,
        runtime_snapshot,
        services,
        Some(Arc::new(db)),
        None,
    )
    .await?;
    finalize_startup_tasks(&state, is_replica, active_probe_user_id, managed).await;
    Ok(state)
}

pub struct LiteStateInputs {
    pub runtime: RuntimeConfig,
    pub monoize_runtime: MonoizeRuntimeConfig,
    pub monoize_store: MonoizeRoutingStore,
    pub model_capability_store: Arc<ModelCapabilityStore>,
    pub image_transform_cache: Arc<ImageTransformCache>,
    pub lite: Arc<dyn crate::auth::LiteGateway>,
}

pub async fn build_lite_state(inputs: LiteStateInputs) -> AppResult<AppState> {
    let http_clients = HttpClients::new(inputs.runtime.node.upstream_proxy_url.as_deref())
        .map_err(|err| startup_error("http_client_init_failed", err))?;
    let services = GatewayServices {
        http_clients,
        trusted_proxies: TrustedProxyConfig::default(),
        cap_verifier: CapVerifier::builtin(),
        image_transform_cache: inputs.image_transform_cache,
        log_broadcast: tokio::sync::broadcast::channel(512).0,
        pending_request_logs: Arc::default(),
        custom_transform_store: CustomTransformStore::in_memory(),
        monoize_store: inputs.monoize_store,
        model_registry_store: ModelRegistryStore::in_memory(inputs.model_capability_store.clone()),
        model_capability_store: inputs.model_capability_store,
    };
    let state = gateway_state(
        inputs.runtime,
        inputs.monoize_runtime,
        services,
        None,
        Some(inputs.lite),
    )
    .await?;
    finalize_startup_tasks(&state, false, None, false).await;
    Ok(state)
}

async fn gateway_state(
    runtime: RuntimeConfig,
    runtime_snapshot: MonoizeRuntimeConfig,
    services: GatewayServices,
    db: Option<Arc<DbServices>>,
    lite: Option<Arc<dyn crate::auth::LiteGateway>>,
) -> AppResult<AppState> {
    let metrics = METRICS.clone()?;
    services
        .http_clients
        .set_ssrf_policy(runtime_snapshot.ssrf_policy.clone());
    let monoize_runtime = Arc::new(tokio::sync::RwLock::new(Arc::new(runtime_snapshot)));
    let channel_affinity = Arc::new(std::sync::Mutex::new(ChannelAffinityCache::default()));
    let response_history = Arc::new(std::sync::Mutex::new(
        crate::handlers::responses_history::ResponseHistoryStore::default(),
    ));
    let background_shutdown = Arc::new(AtomicBool::new(false));
    let mut request_capture =
        RequestCaptureStore::new(&runtime.database_dsn, monoize_runtime.clone());
    let node = Arc::new(runtime.node.clone());
    let started_at = jiff::Timestamp::now();
    let metering = if let Some(db) = &db {
        if !node.is_replica() {
            spawn_recharge_expiry_sweeper(db.user_store.clone(), background_shutdown.clone());
        }
        request_capture = request_capture
            .start(db.db_pool.clone())
            .map_err(|error| startup_error("request_capture_failed", error.to_string()))?;
        initialize_metering(
            &runtime,
            &db.db_pool,
            &db.user_store,
            started_at,
            node.is_replica(),
        )
        .await?
    } else {
        None
    };
    let metering_token_digest = if db.is_some() && !node.is_replica() {
        runtime
            .node
            .replica_token
            .as_deref()
            .filter(|token| !token.is_empty())
            .map(crate::replica::metering::sha256_hex_lower)
    } else {
        None
    };

    Ok(AppState {
        runtime: Arc::new(runtime),
        started_at,
        auth: AuthState::new(),
        http: services.http_clients.global_client(),
        http_clients: services.http_clients,
        node,
        db,
        lite,
        metering,
        metering_token_digest,
        replica_heartbeats: Arc::new(DashMap::new()),
        metrics,
        monoize_store: services.monoize_store,
        monoize_runtime,
        client_wire: None,
        request_config: None,
        channel_health: Arc::new(std::sync::Mutex::new(HashMap::new())),
        response_history,
        channel_affinity,
        affinity_generation: Arc::default(),
        routing_config_revision: Arc::new(AtomicU64::new(0)),
        websocket_supported_overlay: Arc::new(DashMap::new()),
        urp_pool: Arc::default(),
        responses_pool: Arc::default(),
        responses_pool_refresh: Arc::default(),
        settings_update_lock: Arc::new(Mutex::new(())),
        model_capability_store: services.model_capability_store,
        model_registry_store: services.model_registry_store,
        cap_verifier: services.cap_verifier,
        passkey_challenges: Default::default(),
        custom_transform_store: services.custom_transform_store,
        log_broadcast: services.log_broadcast,
        announcement_changes: tokio::sync::watch::channel(()).0,
        pending_request_logs: services.pending_request_logs,
        request_log_admissions: Arc::new(DashMap::new()),
        request_log_tasks: RequestLogTaskTracker::default(),
        background_shutdown,
        sse_connections: Arc::new(DashMap::new()),
        image_transform_cache: services.image_transform_cache,
        request_capture,
        trusted_proxies: services.trusted_proxies,
    })
}

/// A process can install only one global recorder, so every `load_state_with_runtime`
/// call shares the first install outcome.
static METRICS: LazyLock<AppResult<PrometheusHandle>> = LazyLock::new(|| {
    metrics_exporter_prometheus::PrometheusBuilder::new()
        .install_recorder()
        .map_err(|err| startup_error("metrics_init_failed", err))
});

async fn initialize_database(db: &DbPool, is_replica: bool) -> AppResult<()> {
    if !is_replica {
        let write_guard = db.write().await;
        crate::migration::run_startup_migrations(&write_guard)
            .await
            .map_err(|err| startup_error("database_migration_failed", err))?;
    } else {
        // PRP10: replicas verify schema currency without writing.
        crate::migration::verify_schema_current(db.read())
            .await
            .map_err(|err| {
                let code = if err.to_string().contains("replica_schema_pending") {
                    "replica_schema_pending"
                } else {
                    "database_migration_failed"
                };
                startup_error(code, err)
            })?;
    }

    Ok(())
}

pub(crate) fn register_upstream_hosts(global_proxy: Option<&str>, providers: &[MonoizeProvider]) {
    // SAN-D1 step 2: request logs and early errors can name any configured host.
    if let Some(proxy_url) = global_proxy {
        crate::error_sanitize::register_configured_url(proxy_url);
    }
    for channel in providers.iter().flat_map(|provider| &provider.channels) {
        crate::error_sanitize::register_configured_url(&channel.base_url);
        if let Some(proxy_url) = channel.proxy_url.as_deref() {
            crate::error_sanitize::register_configured_url(proxy_url);
        }
    }
}

pub fn spawn_suspend_resume_watcher(state: AppState) {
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

pub(crate) fn spawn_affinity_cleanup(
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

/// RC-X1/RC-X2 (`recharge-system.spec.md`): primary-only expiry sweeper; the first
/// tick runs when background tasks start.
fn spawn_recharge_expiry_sweeper(user_store: UserStore, shutdown: Arc<AtomicBool>) {
    tokio::spawn(async move {
        loop {
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            if let Err(error) = user_store.expire_due_recharge_orders().await {
                tracing::warn!(error, "recharge expiry sweep failed");
            }
            crate::recharge::reconcile_refunds(&user_store).await;
            crate::runtime_settings::wait_interval(|| {
                std::time::Duration::from_secs(crate::recharge::tick_interval_secs())
            })
            .await;
        }
    });
}

/// Replicas build the metering shipment pipeline; primaries drain any delta spool
/// left behind from a previous life as a replica.
async fn initialize_metering(
    runtime: &RuntimeConfig,
    db: &DbPool,
    user_store: &UserStore,
    started_at: jiff::Timestamp,
    is_replica: bool,
) -> AppResult<Option<Arc<crate::replica::metering::ReplicaMetering>>> {
    if !is_replica {
        // PRP9: a promoted node drains leftover delta spool entries before serving.
        if runtime.node.metering_spool_dir.exists() {
            let spool = crate::replica::metering::DeltaSpool::new(
                runtime.node.metering_spool_dir.clone(),
                runtime.node.metering_spool_max_bytes,
            )
            .map_err(|err| startup_error("metering_drain_failed", err))?;
            crate::replica::metering::drain_delta_spool_to_local_db(db, user_store, &spool)
                .await
                .map_err(|err| startup_error("metering_drain_failed", err))?;
        }
        return Ok(None);
    }

    let hostname = std::env::var("HOSTNAME")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    let metering = crate::replica::metering::ReplicaMetering::new(
        runtime.node.metering_spool_dir.clone(),
        runtime.node.metering_spool_max_bytes,
        runtime.node.replica_primary_url.as_deref().unwrap_or(""),
        runtime.node.replica_token.as_deref().unwrap_or(""),
        runtime.node.metering_ship_batch_max_entries,
    )
    .and_then(|metering| {
        // M9: the identity persists in the spool directory, so a restarted replica
        // keeps its heartbeat map entry on the primary instead of adding a new one.
        let replica_id = crate::replica::metering::resolve_replica_identity(
            runtime.node.replica_id.as_deref(),
            &runtime.node.metering_spool_dir,
        )?;
        Ok(
            metering.with_heartbeat_source(crate::replica::metering::ReplicaHeartbeatSource {
                id: replica_id,
                hostname,
                listen: runtime.listen.clone(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                started_at: crate::timestamps::rfc3339(started_at),
            }),
        )
    })
    .map_err(|err| {
        let code = [
            "metering_spool_unwritable",
            "replica_id_invalid",
            "replica_identity_unwritable",
        ]
        .into_iter()
        .find(|prefix| err.starts_with(prefix))
        .unwrap_or("metering_init_failed");
        startup_error(code, err)
    })?;
    let metering = Arc::new(metering);
    metering.spawn_ship_loop(
        user_store.request_log_batcher_clone(),
        user_store.last_used_batcher_clone(),
        runtime.node.metering_ship_interval,
    );
    Ok(Some(metering))
}
