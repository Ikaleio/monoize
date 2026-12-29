use super::{
    CompiledLiteSnapshot, FlushGuard, LiteCommand, LiteRunArgs, LiteRuntime, LogFormat,
    init_config, init_logging, list_profiles,
    listener::{Listeners, Serve},
    load_config,
    reload::Watcher,
    switch_active_profile, term,
};
use crate::app::{AppState, LiteStateInputs, RuntimeConfig, build_app, build_lite_state};
use crate::error::AppError;
use crate::image_transform_cache::ImageTransformCache;
use crate::model_capability_store::ModelCapabilityStore;
use crate::monoize_routing::MonoizeRoutingStore;
use crate::node_config::NodeSettings;
use crate::runtime_settings;
use axum::Router;
use axum::http::StatusCode;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use tokio::sync::watch;

/// Handles non-server `monoize lite` subcommands synchronously, or returns
/// `Ok(Some(run_args))` when `monoize lite [run]` was invoked.
pub fn dispatch_cli(args: impl IntoIterator<Item = String>) -> Result<Option<LiteRunArgs>, String> {
    let ansi = term::stdout_color();
    match super::parse_args(args)? {
        LiteCommand::Help => {
            println!("{}", term::render_help(ansi));
        }
        LiteCommand::Init { config, force } => {
            init_config(&config, force)?;
            println!("{}", term::render_init(&config, ansi));
        }
        LiteCommand::Check { config } => {
            let run = LiteRunArgs {
                config: config.clone(),
                ..Default::default()
            };
            let snapshot = load_config(&run)?;
            println!("{}", term::render_hud(&snapshot, Some(&config), true, ansi));
        }
        LiteCommand::Profiles { config } => {
            let profiles = list_profiles(&config)?;
            println!("{}", term::render_profiles(&config, &profiles, ansi));
        }
        LiteCommand::Use { config, profile } => {
            switch_active_profile(&config, &profile)?;
            println!("{}", term::render_use(&profile, &config, ansi));
        }
        LiteCommand::Run(run) => return Ok(Some(run)),
        LiteCommand::Install { config } => super::install::install(&config)?,
        LiteCommand::Uninstall => super::install::uninstall()?,
        LiteCommand::Status => super::install::status()?,
    }
    Ok(None)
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

pub(super) struct Gateway {
    state: AppState,
    lite: Arc<LiteRuntime>,
    routes_tx: watch::Sender<Router>,
    default_dir: OnceLock<tempfile::TempDir>,
}

impl Gateway {
    pub(super) fn routes(&self) -> watch::Receiver<Router> {
        self.routes_tx.subscribe()
    }

    pub(super) async fn models(&self) -> Vec<String> {
        let snapshot = self.lite.snapshot();
        let index = self
            .state
            .monoize_store
            .model_index()
            .await
            .expect("in-memory model index");
        index
            .visible(
                snapshot.inbound.client_auth().clone(),
                &snapshot.runtime_config.compiled_global_model_redirects,
                &Default::default(),
            )
            .iter()
            .map(|model| model.id.to_string())
            .collect()
    }

    pub(super) fn stop(&self) {
        self.state
            .background_shutdown
            .store(true, Ordering::Release);
        self.state.responses_pool.invalidate();
    }

    pub(super) fn cleanup(&self) {
        let cache = self.state.image_transform_cache.clone();
        tokio::spawn(async move {
            if let Err(error) = cache.cleanup_expired().await {
                tracing::warn!(%error, "image cache cleanup failed");
            }
        });
    }

    pub(super) async fn apply(&mut self, mut next: CompiledLiteSnapshot) -> Result<(), String> {
        resolve_local_paths(&mut next, &self.default_dir)?;
        let state = &mut self.state;
        let old = self.lite.snapshot();
        if old.options.resources().workers != next.options.resources().workers {
            tracing::warn!("Tokio worker changes require restarting monoize lite");
        }
        state.apply_options(&old.options, &next.options).await?;
        runtime_settings::publish(next.options.clone());
        state
            .monoize_store
            .replace_in_memory(next.providers.clone(), next.advertise_models.clone());
        state
            .model_capability_store
            .replace_in_memory(next.capability_rules.clone(), next.model_aliases.clone());
        state.routing_config_revision.fetch_add(1, Ordering::AcqRel);
        let next_runtime = next.runtime_config.clone();
        let profile = next
            .active_profile
            .clone()
            .unwrap_or_else(|| String::from("default"));
        let upstream_count = next.providers.len();
        self.lite.replace(Arc::new(next));
        state
            .apply_runtime_settings_update(next_runtime, true)
            .await;
        let _ = self.routes_tx.send_replace(build_app(state.clone()));
        tracing::info!(
            profile = %profile,
            upstreams = upstream_count,
            "Lite profile active"
        );
        Ok(())
    }

    pub(super) async fn new(
        mut initial: CompiledLiteSnapshot,
        history: Option<Arc<super::history::History>>,
    ) -> Result<Self, AppError> {
        let temp_cache_dir = OnceLock::new();
        resolve_local_paths(&mut initial, &temp_cache_dir)
            .map_err(|e| AppError::new(StatusCode::BAD_REQUEST, "lite_tempdir_failed", e))?;
        let snapshot = Arc::new(initial);
        runtime_settings::publish(snapshot.options.clone());
        let image_transform_cache = Arc::new(
            ImageTransformCache::configured(&snapshot.options)
                .await
                .map_err(|e| {
                    AppError::new(StatusCode::BAD_REQUEST, "lite_image_cache_failed", e)
                })?,
        );

        let mut node = NodeSettings::primary_default();
        node.upstream_proxy_url.clone_from(&snapshot.proxy_url);
        let runtime = RuntimeConfig {
            listen: snapshot.listen.clone(),
            metrics_path: snapshot.metrics_path.clone(),
            database_dsn: String::new(),
            request_log_spool_dir: None,
            node_id: String::new(),
            node,
        };
        let monoize_store = MonoizeRoutingStore::in_memory(
            snapshot.providers.clone(),
            snapshot.advertise_models.clone(),
        );
        let model_capability_store = Arc::new(ModelCapabilityStore::in_memory(
            snapshot.capability_rules.clone(),
            snapshot.model_aliases.clone(),
        ));
        let mut runtime_lite = LiteRuntime::new(Arc::clone(&snapshot));
        runtime_lite.history = history;
        let lite_runtime = Arc::new(runtime_lite);
        let state = build_lite_state(LiteStateInputs {
            runtime,
            monoize_runtime: snapshot.runtime_config.clone(),
            monoize_store,
            model_capability_store,
            image_transform_cache,
            lite: lite_runtime.clone(),
        })
        .await?;

        state.refresh_responses_ws_pool().await;
        let (routes_tx, _) = watch::channel(build_app(state.clone()));
        Ok(Self {
            state,
            lite: lite_runtime,
            routes_tx,
            default_dir: temp_cache_dir,
        })
    }
}

/// Run a foreground gateway with live reconfiguration, without the control socket.
pub async fn run_foreground(
    args: LiteRunArgs,
    snapshot: CompiledLiteSnapshot,
    serve: Serve,
    shutdown: impl Future<Output = ()>,
) -> Result<(), String> {
    let mut listeners = Listeners::new(serve, None);
    let mut watcher = Watcher::new(args.config.clone());
    let mut watch = snapshot.watch;
    let args = Arc::new(args);
    listeners
        .apply_gateway(snapshot)
        .await
        .map_err(|health| super::install::health_message(&health))?;
    let active = listeners.active.as_ref().unwrap();
    let snapshot = active.gateway.lite.snapshot();
    match args.log_format {
        LogFormat::Pretty => eprintln!(
            "\n{}\n",
            term::render_hud(&snapshot, Some(&args.config), false, term::stderr_color())
        ),
        LogFormat::Json => {
            tracing::info!(listen = %snapshot.listen, profile = snapshot.active_profile.as_deref().unwrap_or("default"), "Monoize Lite listening")
        }
    }
    drop(snapshot);
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            _ = listeners.maintain() => {},
            _ = watcher.tick(watch) => {
                let input = args.clone();
                let loaded = tokio::task::spawn_blocking(move ||load_config(&input)).await.expect("Lite config load");
                let result = match loaded {
                    Ok(next) => {
                        let enabled = next.watch;
                        listeners.apply_gateway(next).await.inspect(|()|watch=enabled).map_err(|health|super::install::health_message(&health))
                    }
                    Err(error) => Err(error),
                };
                match result {
                    Ok(()) => tracing::info!(path = %args.config.display(), "Lite config reloaded"),
                    Err(error) => tracing::error!(%error,"Lite reload rejected; keeping current config"),
                }
            }
        }
    }
    listeners.shutdown().await;
    Ok(())
}

/// Install logging and TLS once, before starting Lite's runtime.
pub fn init_lite_process(args: &LiteRunArgs) -> Result<FlushGuard, String> {
    let guard = init_logging(args.log_format)?;
    crate::upstream_websocket::ensure_rustls_crypto_provider();
    Ok(guard)
}
