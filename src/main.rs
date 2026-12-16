use monoize::error::AppError;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    // `args_os`: `args()` panics on non-UTF-8 argv, which would make an ignored
    // argument (or a non-UTF-8 install path) abort startup.
    let first = std::env::args_os().nth(1);
    if matches!(
        first.as_deref().and_then(|arg| arg.to_str()),
        Some("--version" | "-V")
    ) {
        println!("monoize {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let (filter, handle) = tracing_subscriber::reload::Layer::new(
        tracing_subscriber::EnvFilter::new("info,monoize=debug"),
    );
    use tracing_subscriber::prelude::*;
    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().json())
        .init();
    monoize::upstream_websocket::ensure_rustls_crypto_provider();

    // The listening socket outlives background workers. Only a role or durable
    // spool transition needs to drain those workers and rebuild them in place.
    let mut listener = None;
    loop {
        let rt = tokio::runtime::Runtime::new().expect("Tokio runtime");
        match rt.block_on(run(&mut listener, &handle)) {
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

async fn run(
    socket: &mut Option<std::net::TcpListener>,
    filter: &LogHandle,
) -> Result<bool, AppError> {
    use monoize::runtime_settings;
    use tower::ServiceExt;
    let mut state = monoize::app::load_state().await?;
    let mut settings = runtime_settings::subscribe();
    let mut applied = settings.borrow_and_update().clone();
    let set_filter = |value: &str| {
        filter
            .reload(tracing_subscriber::EnvFilter::new(value))
            .expect("installed log filter")
    };
    set_filter(&applied.log_filter);
    let is_replica = state.node.is_replica();
    state.user_store.spawn_background_tasks_for_role(is_replica);

    if !is_replica {
        monoize::price_sync::spawn_auto_sync_scheduler(
            state.http_clients.clone(),
            state.model_price_store.clone(),
            state.model_registry_store.clone(),
            state.settings_store.clone(),
            state.background_shutdown.clone(),
        );
    }

    if !is_replica {
        // PRP11: retention/pending-log deletion is a primary responsibility.
        match state.user_store.cleanup_pending_request_logs().await {
            Ok(n) if n > 0 => tracing::info!(count = n, "cleaned up stale pending request logs"),
            Ok(_) => {}
            Err(e) => tracing::warn!("failed to cleanup pending request logs: {e}"),
        }

        match state.user_store.cleanup_expired_request_logs().await {
            Ok(n) if n > 0 => tracing::info!(count = n, "cleaned up expired request logs"),
            Ok(_) => {}
            Err(e) => tracing::warn!("failed to cleanup expired request logs: {e}"),
        }
    }

    let io_error = |e: std::io::Error| {
        AppError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "listen_failed",
            e.to_string(),
        )
    };
    if socket.is_none() {
        let listener = std::net::TcpListener::bind(&state.runtime.listen).map_err(io_error)?;
        listener.set_nonblocking(true).map_err(io_error)?;
        *socket = Some(listener);
    }
    let listener =
        tokio::net::TcpListener::from_std(socket.as_ref().unwrap().try_clone().map_err(io_error)?)
            .map_err(io_error)?;
    tracing::info!("listening on {}", state.runtime.listen);

    let (routes, active) = tokio::sync::watch::channel(monoize::app::build_app(state.clone()));
    let app = axum::Router::new().fallback_service(tower::service_fn(move |req| {
        let router = active.borrow().clone();
        router.oneshot(req)
    }));
    let (stop, stopping) = tokio::sync::oneshot::channel::<()>();
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = stopping.await;
    });
    let mut server = std::future::IntoFuture::into_future(server);
    let shutdown = shutdown_signal(state.background_shutdown.clone());
    tokio::pin!(shutdown);
    let mut cleanup = tokio::time::interval(
        monoize::image_transform_cache::ImageTransformCache::default_cleanup_interval(),
    );
    let reload = loop {
        tokio::select! {
            result = &mut server => {
                result.map_err(io_error)?;
                return Ok(false);
            }
            _ = &mut shutdown => break false,
            _ = cleanup.tick() => {
                let cache = state.image_transform_cache.clone();
                tokio::spawn(async move {
                    if let Err(error) = cache.cleanup_expired().await {
                        tracing::warn!(%error, "image cache cleanup failed");
                    }
                });
            }
            _ = settings.changed() => {
                let next = settings.borrow_and_update().clone();
                if applied.needs_drain(&next) {
                    break true;
                }
                if let Err(error) = state.apply_options(&applied, &next).await {
                    tracing::error!(%error, "failed to apply runtime settings");
                    continue;
                }
                if next.log_filter != applied.log_filter {
                    set_filter(&next.log_filter);
                }
                let _ = routes.send_replace(monoize::app::build_app(state.clone()));
                applied = next;
                tracing::info!("applied runtime settings");
            }
        }
    };
    state.background_shutdown.store(true, Ordering::Release);
    let _ = stop.send(());
    server.await.map_err(io_error)?;

    let terminal_tasks = state.request_log_tasks.active_count();
    if terminal_tasks > 0 {
        tracing::info!(terminal_tasks, "waiting for terminal request-log tasks");
    }
    state.request_log_tasks.wait_for_idle().await;
    if is_replica {
        // M6: one best-effort shipment attempt; durable spool covers the rest.
        if let Some(metering) = state.metering.as_ref() {
            metering
                .final_ship(
                    &state.user_store.request_log_batcher_clone(),
                    &state.user_store.last_used_batcher_clone(),
                )
                .await;
        }
    } else {
        state.user_store.flush_all_batchers().await;
    }

    if !is_replica {
        match state.user_store.cleanup_pending_request_logs().await {
            Ok(n) if n > 0 => {
                tracing::info!(count = n, "finalized pending request logs on shutdown")
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("failed to cleanup pending request logs on shutdown: {e}"),
        }
    }

    Ok(reload)
}

async fn shutdown_signal(background_shutdown: Arc<AtomicBool>) {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install ctrl+c handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    let signal = tokio::select! {
        _ = ctrl_c => "SIGINT",
        _ = terminate => "SIGTERM",
    };
    background_shutdown.store(true, Ordering::Release);
    tracing::info!(signal, "received shutdown signal");
}
