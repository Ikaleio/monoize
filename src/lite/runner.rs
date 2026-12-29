use super::build_app;
use super::{
    CompiledLiteSnapshot, FlushGuard, LiteCommand, LiteRunArgs, LiteRuntime, LogFormat,
    init_config, init_logging, list_profiles, load_config, spawn_reload, switch_active_profile,
    term,
};
use axum::Router;
use axum::http::StatusCode;
use monoize_core::client_ip::TrustedProxyConfig;
use monoize_core::error::AppError;
use monoize_core::gateway::{Gateway, GatewayInputs, METRICS};
use monoize_core::http_clients::HttpClients;
use monoize_core::image_transform_cache::ImageTransformCache;
use monoize_core::runtime_settings;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub struct PreparedLiteServer {
    pub listen: String,
    pub state: Gateway,
    pub active_routes: watch::Receiver<Router>,
    pub reload_task: JoinHandle<()>,
    pub log_guard: FlushGuard,
    log_format: LogFormat,
    initial_snapshot: Arc<CompiledLiteSnapshot>,
    config_path: PathBuf,
    _temp_cache_dir: Arc<OnceLock<tempfile::TempDir>>,
}

/// Handles non-server `monoize lite` subcommands synchronously, or returns
/// `Ok(Some(run_args))` when `monoize lite [run]` was invoked.
pub fn dispatch_cli(args: impl IntoIterator<Item = String>) -> Result<Option<LiteRunArgs>, String> {
    let ansi = term::stdout_color();
    match super::parse_args(args)? {
        LiteCommand::Help => {
            println!("{}", term::render_help(ansi));
            Ok(None)
        }
        LiteCommand::Init { config, force } => {
            init_config(&config, force)?;
            println!("{}", term::render_init(&config, ansi));
            Ok(None)
        }
        LiteCommand::Check { config } => {
            let run = LiteRunArgs {
                config: config.clone(),
                ..Default::default()
            };
            let snapshot = load_config(&run)?;
            println!("{}", term::render_hud(&snapshot, Some(&config), true, ansi));
            Ok(None)
        }
        LiteCommand::Profiles { config } => {
            let profiles = list_profiles(&config)?;
            println!("{}", term::render_profiles(&config, &profiles, ansi));
            Ok(None)
        }
        LiteCommand::Use { config, profile } => {
            switch_active_profile(&config, &profile)?;
            println!("{}", term::render_use(&profile, &config, ansi));
            Ok(None)
        }
        LiteCommand::Run(run) => Ok(Some(run)),
    }
}

fn resolve_local_paths(
    snapshot: &mut CompiledLiteSnapshot,
    temporary: &OnceLock<tempfile::TempDir>,
) -> Result<(), String> {
    let options = &mut snapshot.options;
    if options.storage != "memory" && options.image_transform_cache_dir.is_empty() {
        if temporary.get().is_none() {
            let dir = tempfile::Builder::new()
                .prefix("monoize-lite-img-")
                .tempdir()
                .map_err(|e| format!("create temporary image cache: {e}"))?;
            let _ = temporary.set(dir);
        }
        options.image_transform_cache_dir = temporary.get().unwrap().path().display().to_string();
    }
    options.metrics_path.clone_from(&snapshot.metrics_path);
    options.upstream_proxy_url = snapshot.proxy_url.clone().unwrap_or_default();
    Ok(())
}

async fn apply_reloaded_snapshot(
    active: Arc<tokio::sync::Mutex<Gateway>>,
    lite: Arc<LiteRuntime>,
    routes_tx: watch::Sender<Router>,
    mut next: CompiledLiteSnapshot,
    default_dir: Arc<OnceLock<tempfile::TempDir>>,
) -> Result<(), String> {
    resolve_local_paths(&mut next, &default_dir)?;
    let mut state = active.lock().await;
    let old = lite.snapshot();
    if old.listen != next.listen
        || old.options.resources().workers != next.options.resources().workers
    {
        tracing::warn!("listener or Tokio worker changes require restarting monoize lite");
    }
    let proxies = TrustedProxyConfig::parse(&next.options.trusted_proxy_cidrs)?;
    state
        .update_resources(&old.options, &next.options, next.proxy_url.as_deref())
        .await?;
    runtime_settings::publish(next.options.clone());
    lite.routes
        .replace(next.providers.clone(), &next.advertise_models);
    lite.capabilities
        .replace(next.capability_rules.clone(), next.model_aliases.clone());
    state.routing_config_revision.fetch_add(1, Ordering::AcqRel);
    let next_runtime = next.runtime_config.clone();
    let profile = next
        .active_profile
        .clone()
        .unwrap_or_else(|| String::from("default"));
    let upstream_count = next.providers.len();
    lite.replace(Arc::new(next));
    state.publish_runtime(next_runtime, true, || {}).await;
    let _ = routes_tx.send_replace(build_app(&state, lite, proxies));
    tracing::info!(
        profile = %profile,
        upstreams = upstream_count,
        "Lite profile active"
    );
    Ok(())
}

pub async fn prepare_server(
    args: LiteRunArgs,
    log_guard: FlushGuard,
    mut initial: CompiledLiteSnapshot,
) -> Result<PreparedLiteServer, AppError> {
    let temp_cache_dir = Arc::new(OnceLock::new());
    resolve_local_paths(&mut initial, &temp_cache_dir)
        .map_err(|e| AppError::new(StatusCode::BAD_REQUEST, "lite_tempdir_failed", e))?;
    let snapshot = Arc::new(initial);
    runtime_settings::publish(snapshot.options.clone());
    let image_transform_cache = Arc::new(
        ImageTransformCache::configured(&snapshot.options)
            .await
            .map_err(|e| AppError::new(StatusCode::BAD_REQUEST, "lite_image_cache_failed", e))?,
    );

    let lite_runtime = Arc::new(LiteRuntime::new(Arc::clone(&snapshot)));
    let http_clients = HttpClients::new(snapshot.proxy_url.as_deref()).map_err(|error| {
        AppError::new(StatusCode::BAD_REQUEST, "http_client_init_failed", error)
    })?;
    let state = Gateway::new(GatewayInputs {
        host: lite_runtime.clone(),
        routes: lite_runtime.routes.clone(),
        capabilities: lite_runtime.capabilities.clone(),
        runtime: Arc::new(tokio::sync::RwLock::new(Arc::new(
            snapshot.runtime_config.clone(),
        ))),
        http_clients,
        image_transform_cache,
        capture: None,
        active_probes: false,
        metrics: METRICS.clone()?,
        shutdown: Arc::default(),
        tasks: Default::default(),
    })
    .await;
    state.start().await;
    let listen = snapshot.listen.clone();
    let watch_enabled = snapshot.watch;
    let default_dir = temp_cache_dir.clone();
    let (routes_tx, active_routes) = watch::channel(build_app(
        &state,
        lite_runtime.clone(),
        TrustedProxyConfig::default(),
    ));
    let log_format = args.log_format;
    let config_path = args.config.clone();
    let initial_snapshot = Arc::clone(&snapshot);
    let reload_state = Arc::new(tokio::sync::Mutex::new(state.clone()));
    let reload_lite = Arc::clone(&lite_runtime);
    let reload_task = spawn_reload(
        args,
        watch_enabled,
        state.background_shutdown.clone(),
        move |next: CompiledLiteSnapshot| {
            apply_reloaded_snapshot(
                reload_state.clone(),
                reload_lite.clone(),
                routes_tx.clone(),
                next,
                default_dir.clone(),
            )
        },
    );

    Ok(PreparedLiteServer {
        listen,
        state,
        active_routes,
        reload_task,
        log_guard,
        log_format,
        initial_snapshot,
        config_path,
        _temp_cache_dir: temp_cache_dir,
    })
}

impl PreparedLiteServer {
    pub fn announce_startup(&self) {
        match self.log_format {
            LogFormat::Pretty => {
                eprintln!(
                    "\n{}\n",
                    term::render_hud(
                        &self.initial_snapshot,
                        Some(&self.config_path),
                        false,
                        term::stderr_color(),
                    )
                );
            }
            LogFormat::Json => {
                tracing::info!(
                    listen = %self.listen,
                    profile = self.initial_snapshot.active_profile.as_deref().unwrap_or("default"),
                    "Monoize Lite listening"
                );
            }
        }
    }

    pub fn shutdown(&self) {
        self.state.invalidate_responses_pool();
    }
}

pub fn init_lite_process(args: &LiteRunArgs) -> Result<FlushGuard, String> {
    let guard = init_logging(args.log_format)?;
    monoize_core::upstream_websocket::ensure_rustls_crypto_provider();
    Ok(guard)
}
