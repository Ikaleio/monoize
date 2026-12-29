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
mod listener;
mod logging;
mod models;
mod profiles;
mod reload;
mod runner;
mod service;
pub mod term;

pub use auth::CompiledLiteInbound;
pub use cli::{
    HELP, LiteCommand, LiteRunArgs, LogFormat, RootCliOutcome, dispatch_root_cli, init_config,
    parse_args,
};
pub use config::{CompiledLiteSnapshot, load_config};
pub use logging::{FlushGuard, init_logging};
pub use models::ModelListUpstream;
pub use profiles::{LiteProfileSummary, list_profiles, switch_active_profile};
pub use runner::{dispatch_cli, init_lite_process, run_foreground};
pub use service::run_service;

use crate::auth::{AuthResult, LiteGateway, LiteRequestError, LiteRequestSummary};
use crate::error::AppResult;
use axum::extract::Request;
use axum::http::HeaderMap;
use axum::response::Response;
use std::sync::{Arc, RwLock};

#[derive(Clone)]
pub struct LiteRuntime {
    current: Arc<RwLock<Arc<CompiledLiteSnapshot>>>,
    history: Option<Arc<history::History>>,
}

impl LiteRuntime {
    pub fn new(snapshot: Arc<CompiledLiteSnapshot>) -> Self {
        Self {
            current: Arc::new(RwLock::new(snapshot)),
            history: None,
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

impl LiteGateway for LiteRuntime {
    fn check_ingress(&self, request: &mut Request) -> Result<(), Box<Response>> {
        self.snapshot().inbound.check_ingress(request)
    }

    fn authenticate(&self, headers: &HeaderMap, gemini_key: Option<&str>) -> AppResult<AuthResult> {
        self.snapshot().inbound.authenticate(headers, gemini_key)
    }

    fn model_list_upstream(&self) -> Option<Arc<ModelListUpstream>> {
        self.snapshot().model_list.clone()
    }

    fn stealth_fallback(&self) -> bool {
        self.snapshot().inbound.stealth
    }

    fn log_request_summary(&self, summary: LiteRequestSummary<'_>) {
        if let Some(history) = &self.history {
            history.summary(&summary);
        }
        logging::log_summary(summary);
    }

    fn log_request_error(&self, error: LiteRequestError<'_>) {
        let snapshot = self.snapshot();
        if let Some(history) = &self.history {
            history.error(&error, &snapshot);
        }
        logging::log_error(error, snapshot.runtime_config.mask_sensitive_info);
    }
}
