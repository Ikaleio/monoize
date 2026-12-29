use monoize_core::error::AppError;
use monoize_core::gateway::server::{
    bind_or_reuse_listener, listen_io_error, serve, shutdown_signal, shutdown_window,
};
use std::{io, pin::Pin, sync::atomic::Ordering, time::Duration};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    match monoize::lite::dispatch_root_cli() {
        Ok(monoize::lite::RootCliOutcome::Serve { bare }) => {
            if bare {
                monoize::app::mark_legacy_bare_startup();
            }
        }
        Ok(monoize::lite::RootCliOutcome::Exit) => return,
        Ok(monoize::lite::RootCliOutcome::Lite(run_args)) => {
            if let Err(err) = run_lite_mode(run_args) {
                let ansi = monoize::lite::term::stderr_color();
                eprintln!("{}", monoize::lite::term::format_cli_error(&err, ansi));
                std::process::exit(1);
            }
            return;
        }
        Err(err) => {
            let ansi = monoize::lite::term::stderr_color();
            eprintln!("{}", monoize::lite::term::format_cli_error(&err, ansi));
            std::process::exit(1);
        }
    }
    let (filter, handle) = tracing_subscriber::reload::Layer::new(
        tracing_subscriber::EnvFilter::new("info,monoize=debug"),
    );
    use tracing_subscriber::prelude::*;
    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().json())
        .init();
    if monoize::app::is_legacy_bare_startup() {
        tracing::warn!(
            "starting without a subcommand is deprecated and will be removed in a future release; update your service command to 'monoize serve'"
        );
    }
    monoize_core::upstream_websocket::ensure_rustls_crypto_provider();

    // The listening socket outlives background workers. Only a role or durable
    // spool transition needs to drain those workers and rebuild them in place.
    let mut listener = None;
    loop {
        let workers = monoize_core::runtime_settings::current()
            .resources()
            .workers;
        let rt = workers.build().expect("Tokio runtime");
        match rt.block_on(run(&mut listener, &handle, workers)) {
            Ok(true) => continue,
            Ok(false) => return,
            Err(err) => {
                eprintln!("error: {}", err.message);
                std::process::exit(1);
            }
        }
    }
}

type LogHandle =
    tracing_subscriber::reload::Handle<tracing_subscriber::EnvFilter, tracing_subscriber::Registry>;

async fn start_role_background_work(state: &monoize::app::AppState, is_replica: bool) {
    let db = state.full_db();
    db.user_store.spawn_background_tasks_for_role(is_replica);
    if is_replica {
        return;
    }
    monoize::price_sync::spawn_auto_sync_scheduler(
        state.gateway.http_clients.clone(),
        db.model_price_store.clone(),
        state.model_registry_store.clone(),
        db.settings_store.clone(),
        state.gateway.background_shutdown.clone(),
    );
    // PRP11: retention/pending-log deletion is a primary responsibility.
    match db.user_store.cleanup_pending_request_logs().await {
        Ok(n) if n > 0 => tracing::info!(count = n, "cleaned up stale pending request logs"),
        Ok(_) => {}
        Err(e) => tracing::warn!("failed to cleanup pending request logs: {e}"),
    }
    let store = db.user_store.clone();
    tokio::spawn(async move {
        match store.cleanup_expired_request_logs().await {
            Ok(n) if n > 0 => tracing::info!(count = n, "cleaned up expired request logs"),
            Ok(_) => {}
            Err(e) => tracing::warn!("failed to cleanup expired request logs: {e}"),
        }
    });
}

fn reload_log_filter(filter: &LogHandle, value: &str) {
    filter
        .reload(tracing_subscriber::EnvFilter::new(value))
        .expect("installed log filter");
}

struct ShutdownContext<'a> {
    state: &'a monoize::app::AppState,
    is_replica: bool,
    started: std::time::Instant,
    http_window: Duration,
    http_deadline: tokio::time::Instant,
    settle_window: Duration,
    ws_force_close: &'a tokio::sync::watch::Sender<()>,
    logs: &'a monoize::db_cache::RequestLogBatcher,
    last_used: &'a monoize::db_cache::LastUsedBatcher,
}

impl ShutdownContext<'_> {
    fn report_writes(&self, phase: &'static str) {
        let (pending_charges, journaled_charge_batches) =
            self.state.full_db().user_store.pending_charge_counts();
        let (pending_logs, journaled_log_batches) = self.logs.pending_counts();
        tracing::info!(
            phase,
            pending_charges,
            journaled_charge_batches,
            pending_logs,
            journaled_log_batches,
            pending_log_bytes = self.logs.pending_bytes(),
            pending_last_used = self.last_used.pending_count(),
            pending_replica_deltas = self
                .state
                .metering
                .as_ref()
                .map_or(0, |m| m.delta_spool().pending_files()),
            drain_ms = self.started.elapsed().as_millis() as u64,
            "shutdown write backlog"
        );
    }

    async fn drain_active_requests(
        &self,
        stopped: Option<Result<tokio::task::JoinSet<()>, tokio::task::JoinError>>,
        server: tokio::task::JoinHandle<tokio::task::JoinSet<()>>,
    ) -> (u64, Result<(), AppError>) {
        // The accept loop only selects on stop, joins and accept. Take its
        // JoinSet even at a zero deadline so every cancellation can be joined.
        let stopped = match stopped {
            Some(result) => result,
            None => server.await,
        };
        let (mut connections, result) = match stopped {
            Ok(connections) => (connections, Ok(())),
            Err(error) => (
                tokio::task::JoinSet::new(),
                Err(listen_io_error(io::Error::other(error))),
            ),
        };
        tracing::info!(
            active_http = connections.len(),
            active_ws = self.ws_force_close.receiver_count(),
            http_budget_secs = self.http_window.as_secs(),
            "stopped accepting connections"
        );
        let finish = async {
            while let Some(result) = connections.join_next().await {
                if let Err(error) = result {
                    tracing::warn!(%error, "HTTP connection failed while draining");
                }
            }
            // Hyper gives up ownership on upgrade. The receiver travels with
            // the socket, including the gap before its WS task starts running.
            self.ws_force_close.closed().await;
        };
        if tokio::time::timeout_at(self.http_deadline, finish)
            .await
            .is_err()
        {
            tracing::warn!(
                active_http = connections.len(),
                active_ws = self.ws_force_close.receiver_count(),
                "HTTP drain deadline reached; cancelling remaining connections"
            );
            connections.shutdown().await;
            self.ws_force_close.send_replace(());
            self.ws_force_close.closed().await;
        }
        let http_ms = self.started.elapsed().as_millis() as u64;
        tracing::info!(
            http_ms,
            active_http = connections.len(),
            active_ws = self.ws_force_close.receiver_count(),
            pending_tasks = self.state.gateway.tasks.active_count(),
            settle_budget_secs = self.settle_window.as_secs(),
            "connections drained; waiting for terminal tasks"
        );
        (http_ms, result)
    }

    async fn drain_settlements_and_db(&self, http_ms: u64) -> Result<(), AppError> {
        // Dropping responses can schedule new terminal work. Start a fresh
        // budget only after cancellation, never against the HTTP deadline.
        if tokio::time::timeout(self.settle_window, self.state.gateway.tasks.wait_for_idle())
            .await
            .is_err()
        {
            tracing::warn!(
                pending_tasks = self.state.gateway.tasks.active_count(),
                "settlement deadline reached; journaling stalled charges and releasing blocked terminal publishers"
            );
            self.state.full_db().user_store.expedite_shutdown();
            // A deadline may change how work finishes, not allow the pool to
            // close under a writer or an admission with no terminal row yet.
            self.state.gateway.tasks.wait_for_idle().await;
        }
        let terminal_ms = self.started.elapsed().as_millis() as u64 - http_ms;
        tracing::info!(
            terminal_ms,
            pending_tasks = self.state.gateway.tasks.active_count(),
            "terminal tasks drained"
        );
        self.report_writes("before_drain");
        if self.is_replica
            && let Some(metering) = self.state.metering.as_ref()
        {
            metering.final_ship(self.logs, self.last_used).await;
        }
        let db = self.state.full_db();
        db.user_store.drain_pending_writes().await;
        self.report_writes("after_drain");
        if !self.is_replica {
            match db.user_store.cleanup_pending_request_logs().await {
                Ok(n) if n > 0 => {
                    tracing::info!(count = n, "finalized pending request logs on shutdown")
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("failed to cleanup pending request logs on shutdown: {e}"),
            }
        }
        self.state.request_capture.stop().await;
        db.db_pool.close().await.map_err(|e| {
            AppError::new(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "database_close_failed",
                e.to_string(),
            )
        })?;
        self.log_shutdown_summary(http_ms, terminal_ms);
        Ok(())
    }

    fn log_shutdown_summary(&self, http_ms: u64, terminal_ms: u64) {
        let spool_bytes = self.logs.pending_bytes();
        let pending_last_used = self.last_used.pending_count();
        let (pending_charges, journaled_charge_batches) =
            self.state.full_db().user_store.pending_charge_counts();
        let pending_replica_deltas = self
            .state
            .metering
            .as_ref()
            .map_or(0, |m| m.delta_spool().pending_files());
        let drain_ms = self.started.elapsed().as_millis() as u64;
        if spool_bytes != 0
            || pending_last_used != 0
            || pending_charges != 0
            || journaled_charge_batches != 0
            || pending_replica_deltas != 0
        {
            tracing::warn!(
                http_ms,
                terminal_ms,
                drain_ms,
                spool_bytes,
                pending_last_used,
                pending_charges,
                journaled_charge_batches,
                pending_replica_deltas,
                "shutdown finished with pending writes"
            );
        } else {
            tracing::info!(
                http_ms,
                terminal_ms,
                drain_ms,
                spool_bytes,
                pending_last_used,
                "shutdown drain completed"
            );
        }
    }
    async fn await_drain_with_heartbeats(
        &self,
        stopped: Option<Result<tokio::task::JoinSet<()>, tokio::task::JoinError>>,
        server: tokio::task::JoinHandle<tokio::task::JoinSet<()>>,
        socket: &mut Option<std::net::TcpListener>,
        shutdown: Pin<&mut impl Future<Output = ()>>,
        mut reload: bool,
    ) -> Result<bool, AppError> {
        let mut shutdown = shutdown;
        let drain = async {
            let (http_ms, result) = self.drain_active_requests(stopped, server).await;
            self.drain_settlements_and_db(http_ms).await?;
            result
        };
        tokio::pin!(drain);
        loop {
            tokio::select! {
                result = &mut drain => return result.map(|()| reload),
                _ = &mut shutdown, if reload => {
                    socket.take();
                    reload = false;
                }
                _ = tokio::time::sleep(Duration::from_secs(5)) => {
                    tracing::warn!(
                        drain_ms = self.started.elapsed().as_millis() as u64,
                        active_ws = self.ws_force_close.receiver_count(),
                        terminal_tasks = self.state.gateway.tasks.active_count(),
                        pending_charges = self.state.full_db().user_store.pending_charge_counts().0,
                        spool_bytes = self.logs.pending_bytes(),
                        pending_last_used = self.last_used.pending_count(),
                        "still draining requests and pending writes"
                    );
                }
            }
        }
    }
}

async fn run(
    socket: &mut Option<std::net::TcpListener>,
    filter: &LogHandle,
    workers: monoize_core::resources::Workers,
) -> Result<bool, AppError> {
    let Some(mut state) = monoize::app::load_server(workers).await? else {
        return Ok(true);
    };
    let mut settings = monoize_core::runtime_settings::subscribe();
    let mut applied = settings.borrow_and_update().clone();
    reload_log_filter(filter, &applied.log_filter);
    let is_replica = state.node.is_replica();
    start_role_background_work(&state, is_replica).await;

    let listener = bind_or_reuse_listener(socket, &state.runtime.listen)?;
    tracing::info!("listening on {}", state.runtime.listen);

    let (routes, active) = tokio::sync::watch::channel(monoize::app::build_app(state.clone()));
    let (stop, stopping) = tokio::sync::oneshot::channel::<()>();
    let (ws_force_close, _) = tokio::sync::watch::channel(());
    let http_window = shutdown_window("MONOIZE_SHUTDOWN_HTTP_DRAIN_SECS", 75);
    let settle_window = shutdown_window("MONOIZE_SHUTDOWN_SETTLE_DRAIN_SECS", 30);
    // Reloading a cache directory may await disk IO. Keep accepting traffic on
    // the previous router until the new snapshot is ready.
    let mut server = tokio::spawn(serve(listener, active, stopping, ws_force_close.clone()));
    let shutdown = shutdown_signal(state.gateway.background_shutdown.clone());
    tokio::pin!(shutdown);
    let mut cleanup = tokio::time::interval(
        monoize_core::image_transform_cache::ImageTransformCache::default_cleanup_interval(),
    );
    cleanup.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut cleaning = tokio::task::JoinSet::new();
    let mut stopped = None;
    let reload = loop {
        tokio::select! {
            result = &mut server => {
                stopped = Some(result);
                break false;
            }
            _ = &mut shutdown => break false,
            _ = cleanup.tick(), if cleaning.is_empty() => {
                let cache = state.gateway.image_transform_cache.clone();
                cleaning.spawn(async move {
                    if let Err(error) = cache.cleanup_expired().await {
                        tracing::warn!(%error, "image cache cleanup failed");
                    }
                });
            }
            result = cleaning.join_next(), if !cleaning.is_empty() => {
                if let Some(Err(error)) = result {
                    tracing::warn!(%error, "image cache cleanup task failed");
                }
            }
            _ = settings.changed() => {
                let next = settings.borrow_and_update().clone();
                if monoize::app::needs_drain(&applied, &next) {
                    break true;
                }
                let result = tokio::select! {
                    _ = &mut shutdown => break false,
                    result = state.apply_options(&applied, &next) => result,
                };
                if let Err(error) = result {
                    tracing::error!(%error, "failed to apply runtime settings");
                    continue;
                }
                if next.log_filter != applied.log_filter {
                    reload_log_filter(filter, &next.log_filter);
                }
                let _ = routes.send_replace(monoize::app::build_app(state.clone()));
                applied = next;
                tracing::info!("applied runtime settings");
            }
        }
    };
    let started = std::time::Instant::now();
    let http_deadline = tokio::time::Instant::now() + http_window;
    state
        .gateway
        .background_shutdown
        .store(true, Ordering::Release);
    let _ = stop.send(());
    if !reload {
        socket.take();
    }
    let db = state.full_db();
    let logs = db.user_store.request_log_batcher_clone();
    let last_used = db.user_store.last_used_batcher_clone();
    let ctx = ShutdownContext {
        state: &state,
        is_replica,
        started,
        http_window,
        http_deadline,
        settle_window,
        ws_force_close: &ws_force_close,
        logs: &logs,
        last_used: &last_used,
    };
    ctx.await_drain_with_heartbeats(stopped, server, socket, shutdown, reload)
        .await
}

fn run_lite_mode(run_args: monoize::lite::LiteRunArgs) -> Result<(), String> {
    let log_guard = monoize::lite::init_lite_process(&run_args)?;
    let snapshot = monoize::lite::load_config(&run_args)?;
    let rt = snapshot
        .options
        .resources()
        .workers
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(run_lite_server(run_args, log_guard, snapshot))
        .map_err(|e| e.message.clone())
}

async fn run_lite_server(
    args: monoize::lite::LiteRunArgs,
    log_guard: monoize::lite::FlushGuard,
    snapshot: monoize::lite::CompiledLiteSnapshot,
) -> Result<(), AppError> {
    let prepared = monoize::lite::prepare_server(args, log_guard, snapshot).await?;
    let mut socket = None;
    let listener = bind_or_reuse_listener(&mut socket, &prepared.listen)?;
    prepared.announce_startup();
    let (stop, stopping) = tokio::sync::oneshot::channel::<()>();
    let (ws_force_close, _) = tokio::sync::watch::channel(());
    let http_window = shutdown_window("MONOIZE_SHUTDOWN_HTTP_DRAIN_SECS", 30);
    let mut server = tokio::spawn(serve(
        listener,
        prepared.active_routes.clone(),
        stopping,
        ws_force_close.clone(),
    ));
    let shutdown = shutdown_signal(prepared.state.background_shutdown.clone());
    tokio::pin!(shutdown);
    let mut cleanup = tokio::time::interval(
        monoize_core::image_transform_cache::ImageTransformCache::default_cleanup_interval(),
    );
    cleanup.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut stopped = None;
    loop {
        tokio::select! {
            result = &mut server => {
                stopped = Some(result);
                break;
            }
            _ = &mut shutdown => break,
            _ = cleanup.tick() => {
                let cache = prepared.state.image_transform_cache.clone();
                tokio::spawn(async move {
                    if let Err(error) = cache.cleanup_expired().await {
                        tracing::warn!(%error, "image cache cleanup failed");
                    }
                });
            }
        }
    }
    prepared
        .state
        .background_shutdown
        .store(true, Ordering::Release);
    prepared.reload_task.abort();
    let _ = stop.send(());
    let mut connections = match stopped {
        Some(Ok(set)) => set,
        None => server.await.unwrap_or_default(),
        Some(Err(_)) => tokio::task::JoinSet::new(),
    };
    let finish = async {
        while connections.join_next().await.is_some() {}
        ws_force_close.closed().await;
    };
    if tokio::time::timeout(http_window, finish).await.is_err() {
        connections.shutdown().await;
        ws_force_close.send_replace(());
        ws_force_close.closed().await;
    }
    prepared.shutdown();
    Ok(())
}
