mod auth;
mod cli;
mod config;
mod logging;
mod models;
mod profiles;
mod reload;
mod runner;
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
pub use reload::spawn_reload;
pub use runner::{PreparedLiteServer, dispatch_cli, init_lite_process, prepare_server};

use crate::auth::{AuthResult, LiteGateway, LiteRequestError, LiteRequestSummary};
use crate::error::AppResult;
use axum::extract::Request;
use axum::http::HeaderMap;
use axum::response::Response;
use std::sync::{Arc, RwLock};

#[derive(Clone)]
pub struct LiteRuntime {
    current: Arc<RwLock<Arc<CompiledLiteSnapshot>>>,
}

impl LiteRuntime {
    pub fn new(snapshot: Arc<CompiledLiteSnapshot>) -> Self {
        Self {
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
        logging::log_summary(summary);
    }

    fn log_request_error(&self, error: LiteRequestError<'_>) {
        logging::log_error(error, self.snapshot().runtime_config.mask_sensitive_info);
    }
}
