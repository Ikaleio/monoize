use super::build_app;
use super::{
    CompiledLiteSnapshot, FlushGuard, LiteCommand, LiteRunArgs, LiteRuntime, LogFormat,
    init_config, init_logging, list_profiles,
    listener::{Listeners, Serve},
    load_config,
    reload::Watcher,
    switch_active_profile, term,
};
use axum::Router;
use axum::http::StatusCode;
use monoize_core::client_ip::TrustedProxyConfig;
use monoize_core::error::AppError;
use monoize_core::gateway::{Gateway as CoreGateway, GatewayInputs, METRICS};
use monoize_core::http_clients::HttpClients;
use monoize_core::image_transform_cache::ImageTransformCache;
use monoize_core::runtime_settings;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use tokio::sync::watch;

/// Handles non-server `monoize lite` subcommands synchronously, or returns
/// `Ok(Some(run_args))` when `monoize lite [run]` was invoked.
pub fn dispatch_cli(
    args: impl IntoIterator<Item = String>,
    standalone: bool,
) -> Result<Option<LiteRunArgs>, String> {
    let ansi = term::stdout_color();
    let command = |text: String| {
        if standalone {
            text.replace("monoize lite", "monoize-lite")
        } else {
            text
        }
    };
    match super::parse_args(args)? {
        LiteCommand::Help => {
            println!("{}", command(term::render_help(ansi)));
            if standalone {
                println!("  monoize-lite update   Check for and install a signed stable update");
            }
        }
        LiteCommand::Init { config, force } => {
            init_config(&config, force)?;
            println!("{}", command(term::render_init(&config, ansi)));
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
        LiteCommand::Launch { client, args } => super::install::launch(client, args)?,
        LiteCommand::Undo(client) => super::install::undo(client)?,
        LiteCommand::Install { config } => super::install::install(&config, standalone)?,
        LiteCommand::Uninstall => super::install::uninstall()?,
        LiteCommand::Status => super::install::status(standalone)?,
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
    pub state: CoreGateway,
    lite: Arc<LiteRuntime>,
    routes_tx: watch::Sender<Router>,
    default_dir: OnceLock<tempfile::TempDir>,
}

impl Gateway {
    pub(super) fn routes(&self) -> watch::Receiver<Router> {
        self.routes_tx.subscribe()
    }

    pub(super) fn models(&self) -> Vec<String> {
        let snapshot = self.lite.snapshot();
        self.lite.routes.catalog().visible_names(
            snapshot.inbound.client_auth().clone(),
            &snapshot.runtime_config.compiled_global_model_redirects,
        )
    }

    pub(super) fn stop(&self) {
        self.state
            .background_shutdown
            .store(true, Ordering::Release);
        self.state.invalidate_responses_pool();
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
        let proxies = TrustedProxyConfig::parse(&next.options.trusted_proxy_cidrs)?;
        state
            .update_resources(&old.options, &next.options, next.proxy_url.as_deref())
            .await?;
        runtime_settings::publish(next.options.clone());
        self.lite
            .routes
            .replace(next.providers.clone(), &next.advertise_models);
        self.lite
            .capabilities
            .replace(next.capability_rules.clone(), next.model_aliases.clone());
        let unchanged: std::collections::HashSet<&str> = next
            .providers
            .iter()
            .filter(|p| p.enabled)
            .flat_map(|p| {
                let previous = old.providers.iter().find(|v| v.id == p.id);
                p.channels
                    .iter()
                    .filter(move |c| c.enabled && previous.is_some_and(|v| v.channels.contains(c)))
                    .map(|c| c.id.as_str())
            })
            .collect();
        state
            .channel_affinity
            .lock()
            .unwrap()
            .retain(|_, binding| unchanged.contains(binding.channel_id.as_ref()));
        {
            let mut health = state.channel_health.lock().unwrap();
            state.routing_config_revision.fetch_add(1, Ordering::AcqRel);
            health.retain(|key, _| {
                let id = key.split_once("::").map_or(key.as_str(), |(id, _)| id);
                let Some(before) = old
                    .providers
                    .iter()
                    .find(|p| p.channels.iter().any(|c| c.id == id))
                else {
                    return false;
                };
                next.providers
                    .iter()
                    .find(|p| p.id == before.id)
                    .is_some_and(|p| {
                        p.channels == before.channels
                            && p.circuit_breaker_enabled == before.circuit_breaker_enabled
                            && p.per_model_circuit_break == before.per_model_circuit_break
                            && p.active_probe_interval_seconds_override
                                == before.active_probe_interval_seconds_override
                            && p.active_probe_model_override == before.active_probe_model_override
                            && p.active_probe_success_threshold_override
                                == before.active_probe_success_threshold_override
                            && p.active_probe_stream_override == before.active_probe_stream_override
                    })
            });
        }
        let next_runtime = next.runtime_config.clone();
        let profile = next
            .active_profile
            .clone()
            .unwrap_or_else(|| String::from("default"));
        let upstream_count = next.providers.len();
        self.lite.replace(Arc::new(next));
        state.publish_runtime(next_runtime, true, || {}).await;
        let _ = self
            .routes_tx
            .send_replace(build_app(state, self.lite.clone(), proxies));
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

        let mut runtime_lite = LiteRuntime::new(Arc::clone(&snapshot));
        runtime_lite.history = history;
        let lite_runtime = Arc::new(runtime_lite);
        let http_clients = HttpClients::new(snapshot.proxy_url.as_deref()).map_err(|error| {
            AppError::new(StatusCode::BAD_REQUEST, "http_client_init_failed", error)
        })?;
        let state = CoreGateway::new(GatewayInputs {
            host: lite_runtime.clone(),
            routes: lite_runtime.routes.clone(),
            capabilities: lite_runtime.capabilities.clone(),
            runtime: Arc::new(tokio::sync::RwLock::new(Arc::new(
                snapshot.runtime_config.clone(),
            ))),
            http_clients,
            image_transform_cache,
            capture: None,
            active_probes: monoize_core::gateway::ActiveProbes::Configured,
            metrics: METRICS.clone()?,
            shutdown: Arc::default(),
            tasks: Default::default(),
        })
        .await;
        state.start().await;
        tokio::spawn(super::recovery::run(state.clone(), lite_runtime.clone()));
        let (routes_tx, _) = watch::channel(build_app(
            &state,
            lite_runtime.clone(),
            TrustedProxyConfig::default(),
        ));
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
    monoize_core::upstream_websocket::ensure_rustls_crypto_provider();
    Ok(guard)
}
