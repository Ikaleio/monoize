//! The host supplies policy and observes the lifetime of each admitted request.
use crate::auth::AuthResult;
use crate::error::{AppError, AppResult};
use crate::handlers::{MonoizeAttempt, TriedProvider};
use crate::monoize_routing::{ModelTokenLimits, MonoizeProvider, RoutingCatalog};
use crate::transforms::Scripts;
use crate::upstream::reader::Meter;
use crate::urp::{self, ApiError, Usage, capabilities::CapabilityCatalog};
use axum::{
    http::{HeaderMap, Uri},
    response::Response,
};
use std::{collections::HashMap, sync::Arc};

#[async_trait::async_trait]
pub trait Routes: Send + Sync {
    async fn catalog(&self) -> Result<Arc<RoutingCatalog>, String>;
    async fn providers(&self) -> Result<Vec<MonoizeProvider>, String>;

    /// Only hosts with an administrative Playground expose disabled routes.
    async fn pinned_catalog(&self, _id: &str) -> Result<Option<RoutingCatalog>, String> {
        Ok(None)
    }

    /// A read-only source keeps learned capabilities in the gateway's overlay.
    async fn remember_websocket(
        &self,
        _id: &str,
        _supported: bool,
    ) -> Option<Result<bool, String>> {
        None
    }
}

#[async_trait::async_trait]
pub trait Capabilities: Send + Sync {
    async fn catalog(&self) -> Result<Arc<CapabilityCatalog>, String>;
}

#[async_trait::async_trait]
pub trait Host: Send + Sync {
    async fn authenticate(
        &self,
        headers: &HeaderMap,
        gemini_key: Option<&str>,
    ) -> AppResult<AuthResult>;

    /// Called under the runtime read lock, once per HTTP request or socket turn.
    fn session(self: Arc<Self>) -> Arc<dyn Session>;

    async fn token_limits(
        &self,
        ids: &[&str],
        include_context_band: bool,
    ) -> Result<HashMap<String, ModelTokenLimits>, String>;

    /// No delegation means that the gateway answers from its own catalog.
    async fn model_list(
        &self,
        _key: &str,
        _headers: &HeaderMap,
        _uri: &Uri,
        _gemini: bool,
    ) -> Option<AppResult<Response>> {
        None
    }

    /// No script engine means only built-in rules are available.
    fn scripts(&self) -> Option<Arc<dyn Scripts>> {
        None
    }
}

/// A snapshot shared by all route lookups and attempts of one request.
#[async_trait::async_trait]
pub trait Session: Send + Sync {
    async fn group_ratios(&self) -> Result<&HashMap<String, String>, String>;

    /// After channel filtering, before affinity. Unrestricted hosts keep every route.
    async fn price_attempts(
        &self,
        _model: &str,
        attempts: Vec<MonoizeAttempt>,
    ) -> AppResult<Vec<MonoizeAttempt>> {
        Ok(attempts)
    }

    /// After socket and media binding, before dispatch. May narrow the attempts or refuse admission.
    async fn open(
        self: Arc<Self>,
        auth: &AuthResult,
        context: RequestLogContext<'_>,
        attempts: &mut Vec<MonoizeAttempt>,
        request: Option<&urp::Request>,
        warmup: bool,
    ) -> AppResult<Box<dyn RequestRecord>>;
}

/// One owner from admission to the terminal outcome. Dropping it abandons the request.
#[async_trait::async_trait]
pub trait RequestRecord: Send + Sync {
    /// The transformed request, immediately before encoding it for an attempt.
    fn prepared(&mut self, _attempt: &MonoizeAttempt, _request: &urp::Request) {}

    /// Only complete answers can be refused before reaching the client.
    fn check_usage(&self, _attempt: &MonoizeAttempt, _usage: Option<&Usage>) -> AppResult<()> {
        Ok(())
    }

    /// The channel has answered. Until now a socket warmup was invisible.
    fn channel(
        &self,
        _auth: &AuthResult,
        _context: RequestLogContext<'_>,
        _attempt: &MonoizeAttempt,
        _usage: Option<&Usage>,
    ) {
    }

    /// An upstream usage report arrived while reading the stream, including before first output.
    fn live(&self, _meter: &Meter, _ttfb_ms: Option<u64>) {}

    /// Arm the barrier for the next request before closing the downstream body.
    fn before_eof(&mut self, _auth: &AuthResult) {}

    /// The client connection handled a warmup locally. There is no terminal outcome.
    fn cancel(self: Box<Self>) {}

    /// After encoding a complete answer or closing a stream. A failed settlement does not
    /// withdraw a delivered answer, but prevents a stream from renewing its affinity.
    async fn settle(
        &mut self,
        _auth: &AuthResult,
        _attempt: &MonoizeAttempt,
        _answer: Answer<'_>,
    ) -> SettlementStatus {
        SettlementStatus::Settled
    }

    /// Called once after settlement or an error that ended dispatch.
    fn finish(
        self: Box<Self>,
        auth: &AuthResult,
        context: RequestLogContext<'_>,
        outcome: Outcome<'_>,
    );
}

/// Settlement failures are logged without withdrawing a delivered answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettlementStatus {
    Settled,
    Failed,
}

pub enum Answer<'a> {
    Whole(&'a Meter),
    Stream(&'a Meter, usize),
    Json(Option<&'a Usage>),
}

pub enum Outcome<'a> {
    Success(&'a MonoizeAttempt, RequestLogSuccess<'a>),
    Error(Option<&'a MonoizeAttempt>, &'a AppError, Vec<TriedProvider>),
    StreamError(&'a MonoizeAttempt, RequestLogStreamError<'a>),
}

/// Request identity and timing shared by pending and terminal snapshots.
#[derive(Clone, Copy)]
pub struct RequestLogContext<'a> {
    pub model: &'a str,
    pub is_stream: bool,
    pub started_at: std::time::Instant,
    pub request_id: Option<&'a str>,
    pub request_ip: Option<&'a str>,
    /// Recorded on terminal rows only; pending snapshots never carry it.
    pub reasoning_effort: Option<&'a str>,
}

pub struct RequestLogSuccess<'a> {
    pub usage: Option<&'a Usage>,
    pub ttfb_ms: Option<u64>,
    pub ttft_ms: Option<u64>,
    /// The accounts of a stream, to say how one without usage ended.
    pub meter: Option<&'a Meter>,
    pub tried_providers: Vec<TriedProvider>,
    pub client_gone: bool,
    pub upstream_response_model: Option<String>,
    pub upstream_dispatch: Option<crate::upstream_websocket::UpstreamDispatch>,
}

pub struct RequestLogStreamError<'a> {
    pub ttfb_ms: Option<u64>,
    pub ttft_ms: Option<u64>,
    pub error: &'a ApiError,
    pub tried_providers: Vec<TriedProvider>,
    pub usage: Option<&'a Usage>,
}

/// What a log row says about an error that the provider or the settlement reported.
pub struct LoggedError<'a> {
    pub status: u16,
    pub code: &'a str,
    pub message: &'a str,
}

impl<'a> From<&'a ApiError> for LoggedError<'a> {
    fn from(error: &'a ApiError) -> Self {
        let details = crate::error::StreamErrorDetails::of(error);
        Self {
            status: details.status().as_u16(),
            code: details
                .code
                .or(details.error_type)
                .unwrap_or("upstream_error"),
            message: error.message.as_deref().unwrap_or("upstream error"),
        }
    }
}

impl<'a> From<&'a AppError> for LoggedError<'a> {
    fn from(error: &'a AppError) -> Self {
        Self {
            status: error.status.as_u16(),
            code: &error.code,
            message: error.internal_message.as_deref().unwrap_or(&error.message),
        }
    }
}
