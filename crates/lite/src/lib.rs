mod api;
mod auth;
mod cli;
mod clients;
mod config;
mod control;
mod edit;
mod files;
mod history;
mod install;
mod lifecycle;
mod listener;
mod logging;
mod models;
mod profiles;
mod recovery;
mod reload;
mod runner;
mod secrets;
mod service;
pub mod term;
mod update;

pub use auth::CompiledLiteInbound;
pub use cli::{HELP, LiteCommand, LiteRunArgs, LogFormat, init_config, parse_args};
pub use config::{CompiledLiteSnapshot, load_config};
#[cfg(windows)]
pub use install::drain;
pub use logging::{FlushGuard, init_logging};
pub use models::ModelListUpstream;
pub use profiles::{LiteProfileSummary, list_profiles, switch_active_profile};
pub use runner::{dispatch_cli, init_lite_process, run_foreground};
pub use service::run_service;
pub use update::update;

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
};
use monoize_core::auth::AuthResult;
use monoize_core::client_ip::TrustedProxyConfig;
use monoize_core::error::AppResult;
use monoize_core::gateway::{Gateway, host::*, router};
use monoize_core::handlers::MonoizeAttempt;
use monoize_core::monoize_routing::{ModelTokenLimits, memory};
use monoize_core::urp::{Protocol, Usage};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

#[derive(Clone)]
pub struct LiteRuntime {
    current: Arc<RwLock<Arc<CompiledLiteSnapshot>>>,
    history: Option<Arc<history::History>>,
    routes: Arc<memory::Routes>,
    capabilities: Arc<memory::Capabilities>,
}

impl LiteRuntime {
    pub fn new(snapshot: Arc<CompiledLiteSnapshot>) -> Self {
        Self {
            routes: Arc::new(memory::Routes::new(
                snapshot.providers.clone(),
                &snapshot.advertise_models,
            )),
            capabilities: Arc::new(memory::Capabilities::new(
                snapshot.capability_rules.clone(),
                snapshot.model_aliases.clone(),
            )),
            history: None,
            current: Arc::new(RwLock::new(snapshot)),
        }
    }

    pub fn snapshot(&self) -> Arc<CompiledLiteSnapshot> {
        Arc::clone(&self.current.read().expect("Lite snapshot lock poisoned"))
    }

    pub fn replace(&self, snapshot: Arc<CompiledLiteSnapshot>) {
        let mut current = self.current.write().expect("Lite snapshot lock poisoned");
        let previous = std::mem::replace(&mut *current, snapshot);
        drop(current);
        drop(previous);
    }
}

#[async_trait::async_trait]
impl Host for LiteRuntime {
    async fn authenticate(
        &self,
        headers: &HeaderMap,
        gemini_key: Option<&str>,
    ) -> AppResult<AuthResult> {
        self.snapshot().inbound.authenticate(headers, gemini_key)
    }

    fn session(self: Arc<Self>) -> Arc<dyn Session> {
        self
    }

    async fn model_list(
        &self,
        key: &str,
        headers: &HeaderMap,
        uri: &Uri,
        gemini: bool,
    ) -> Option<AppResult<Response>> {
        let source = self.snapshot().model_list.clone()?;
        if gemini && !source.is_gemini() {
            return None;
        }
        Some(source.fetch(key, headers, uri).await)
    }

    async fn token_limits(
        &self,
        ids: &[&str],
        _include_context_band: bool,
    ) -> Result<HashMap<String, ModelTokenLimits>, String> {
        // Lite has no registry. Only an operator rule can set a Responses output limit;
        // discovery already resolves each model against its actual channel.
        if !self
            .snapshot()
            .capability_rules
            .iter()
            .any(|rule| rule.enabled && rule.patch.default_max_tokens.is_some())
        {
            return Ok(HashMap::new());
        }
        let catalog = self.capabilities.catalog();
        let mut limits = HashMap::new();
        for &id in ids {
            let resolved = catalog.resolve(Some(Protocol::Responses), None, id, None);
            if let Some(limit) = resolved.capabilities.default_max_tokens {
                limits.insert(
                    id.to_owned(),
                    ModelTokenLimits {
                        max_input_tokens: None,
                        max_output_tokens: Some(i64::try_from(limit).unwrap_or(i64::MAX)),
                        max_tokens: None,
                        context_band: None,
                    },
                );
            }
        }
        Ok(limits)
    }
}

#[async_trait::async_trait]
impl Session for LiteRuntime {
    async fn group_ratios(&self) -> Result<&HashMap<String, String>, String> {
        static EMPTY: std::sync::LazyLock<HashMap<String, String>> =
            std::sync::LazyLock::new(HashMap::new);
        Ok(&EMPTY)
    }

    async fn open(
        self: Arc<Self>,
        auth: &AuthResult,
        context: RequestLogContext<'_>,
        attempts: &mut Vec<MonoizeAttempt>,
        _request: Option<&monoize_core::urp::Request>,
        warmup: bool,
    ) -> AppResult<Box<dyn RequestRecord>> {
        let pending = if warmup {
            None
        } else {
            self.history
                .as_ref()
                .and_then(|h| h.open(auth, context, attempts.first()))
        };
        Ok(Box::new(LiteRecord(self, pending)))
    }
}

// Error redaction follows the current configuration, even if it changed during the request.
struct LiteRecord(Arc<LiteRuntime>, Option<String>);
impl Drop for LiteRecord {
    fn drop(&mut self) {
        if let (Some(h), Some(id)) = (&self.0.history, &self.1) {
            h.cancel(id);
        }
    }
}

#[async_trait::async_trait]
impl RequestRecord for LiteRecord {
    fn finish(
        mut self: Box<Self>,
        auth: &AuthResult,
        context: RequestLogContext<'_>,
        outcome: Outcome<'_>,
    ) {
        if let Some(history) = &self.0.history {
            history.finish(auth, context, &outcome, &self.0.snapshot(), self.1.take());
        }
        let (attempt, error) = match outcome {
            Outcome::Success(attempt, success) => {
                let usage = success.usage.filter(|usage| usage.has_counts());
                let counts = usage.map(Usage::total);
                logging::log_summary(LiteRequestSummary {
                    request_id: context.request_id,
                    logical_model: context.model,
                    upstream_model: &attempt.upstream_model,
                    provider_id: &attempt.provider_id,
                    channel_id: &attempt.channel_id,
                    is_stream: context.is_stream,
                    client_gone: success.client_gone,
                    duration_ms: context.started_at.elapsed().as_millis() as u64,
                    ttfb_ms: success.ttfb_ms,
                    ttft_ms: success.ttft_ms,
                    usage: counts.as_ref(),
                    dispatch: success.upstream_dispatch,
                });
                return;
            }
            Outcome::Error(attempt, error, _) => (attempt, LoggedError::from(error)),
            Outcome::StreamError(attempt, report) => {
                (Some(attempt), LoggedError::from(report.error))
            }
        };
        let mask = self.0.snapshot().runtime_config.mask_sensitive_info;
        logging::log_error(lite_request_error(context, attempt, error), mask);
    }
}

pub struct LiteRequestSummary<'a> {
    pub request_id: Option<&'a str>,
    pub logical_model: &'a str,
    pub upstream_model: &'a str,
    pub provider_id: &'a str,
    pub channel_id: &'a str,
    pub is_stream: bool,
    pub client_gone: bool,
    pub duration_ms: u64,
    pub ttfb_ms: Option<u64>,
    pub ttft_ms: Option<u64>,
    pub usage: Option<&'a monoize_core::urp::TokenCounts>,
    pub dispatch: Option<monoize_core::upstream_websocket::UpstreamDispatch>,
}

pub struct LiteRequestError<'a> {
    pub request_id: Option<&'a str>,
    pub logical_model: &'a str,
    pub provider_id: Option<&'a str>,
    pub channel_id: Option<&'a str>,
    pub is_stream: bool,
    pub status: u16,
    pub code: &'a str,
    pub message: &'a str,
    pub duration_ms: u64,
}

fn lite_request_error<'a>(
    context: RequestLogContext<'a>,
    attempt: Option<&'a MonoizeAttempt>,
    error: LoggedError<'a>,
) -> LiteRequestError<'a> {
    let LoggedError {
        status,
        code,
        message,
    } = error;
    LiteRequestError {
        request_id: context.request_id,
        logical_model: context.model,
        provider_id: attempt.map(|a| a.provider_id.as_str()),
        channel_id: attempt.map(|a| a.channel_id.as_str()),
        is_stream: context.is_stream,
        status,
        code,
        message,
        duration_ms: context.started_at.elapsed().as_millis() as u64,
    }
}

async fn lite_ingress_middleware(
    axum::extract::State(lite): axum::extract::State<Arc<LiteRuntime>>,
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if let Err(response) = lite.snapshot().inbound.check_ingress(&mut request) {
        return *response;
    }
    next.run(request).await
}

async fn lite_fallback(State(lite): State<Arc<LiteRuntime>>) -> axum::response::Response {
    if lite.snapshot().inbound.stealth {
        return StatusCode::NOT_FOUND.into_response();
    }
    (
        StatusCode::NOT_FOUND,
        axum::Json(json!({"error": {"code": "not_found", "message": "not found"}})),
    )
        .into_response()
}

async fn codex_usage(State(state): State<Gateway>, headers: HeaderMap) -> AppResult<Response> {
    monoize_core::handlers::auth_tenant(&headers, &state).await?;
    Ok(monoize_core::balance_compat::codex(true, None))
}

async fn deepseek_balance(State(state): State<Gateway>, headers: HeaderMap) -> AppResult<Response> {
    monoize_core::handlers::auth_tenant(&headers, &state).await?;
    Ok(monoize_core::balance_compat::deepseek(true, "0"))
}

fn build_app(state: &Gateway, lite: Arc<LiteRuntime>, proxies: TrustedProxyConfig) -> Router {
    let balance = Router::new()
        .route("/api/codex/usage", get(codex_usage))
        .route("/user/balance", get(deepseek_balance))
        .layer(tower_http::cors::CorsLayer::very_permissive());
    let routes = router::routes()
        .route(
            &lite.snapshot().metrics_path,
            get(monoize_core::handlers::metrics),
        )
        .merge(balance)
        .with_state(state.clone());
    // Strip a path prefix before matching routes. Stealth misses must not reveal request IDs.
    let gateway = router::layers(routes, state, proxies)
        .fallback(axum::routing::any(lite_fallback).with_state(lite.clone()));
    Router::new()
        .fallback_service(gateway)
        .layer(axum::middleware::from_fn_with_state(
            lite,
            lite_ingress_middleware,
        ))
        .layer(axum::middleware::from_fn(
            monoize_core::handlers::gemini::remove_query_key,
        ))
}

/// Run the gateway, either in the foreground or under the per-user service manager.
pub fn run(run_args: LiteRunArgs) -> Result<(), String> {
    let _log_guard = init_lite_process(&run_args)?;
    if run_args.service {
        return run_service(
            run_args.config,
            serve_lite,
            monoize_core::gateway::server::shutdown_signal,
        );
    }
    let snapshot = load_config(&run_args)?;
    let rt = snapshot
        .options
        .resources()
        .workers
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(run_foreground(
        run_args,
        snapshot,
        serve_lite,
        monoize_core::gateway::server::shutdown_signal(Arc::default()),
    ))
}

fn serve_lite(
    listener: tokio::net::TcpListener,
    active: tokio::sync::watch::Receiver<axum::Router>,
    stopping: tokio::sync::oneshot::Receiver<()>,
    released: tokio::sync::oneshot::Sender<()>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let (ws_force_close, _) = tokio::sync::watch::channel(());
        let http_window =
            monoize_core::gateway::server::shutdown_window("MONOIZE_SHUTDOWN_HTTP_DRAIN_SECS", 30);
        let mut connections = monoize_core::gateway::server::serve(
            listener,
            active,
            stopping,
            ws_force_close.clone(),
        )
        .await;
        let _ = released.send(());
        let finish = async {
            while connections.join_next().await.is_some() {}
            ws_force_close.closed().await;
        };
        if tokio::time::timeout(http_window, finish).await.is_err() {
            connections.shutdown().await;
            ws_force_close.send_replace(());
            ws_force_close.closed().await;
        }
    })
}
