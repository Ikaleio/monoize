mod connect;
mod event;
mod feeder;
mod history;
mod lane;
mod mux;
pub(crate) mod native;
mod open;
mod pool;
mod prepared_prefix;
mod preserve;
mod report;
mod stored;
mod timing;
mod wire;

use crate::error::AppError;
use crate::monoize_routing::{ResponsesDialect, ResponsesOptions, ResponsesTransport};
use crate::urp::{Native, Request};
use async_trait::async_trait;
use axum::http::StatusCode;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, mpsc, watch};
use tokio::time::{Duration, timeout};

pub(crate) use connect::connect_responses_websocket;
use connect::connect_with_turn_state;
pub use connect::{HandshakeError, ensure_rustls_crypto_provider, handshake_app_error};
pub(crate) use event::{
    hot_midstream_event_static, inspect_top_level_event, is_hot_midstream_event,
};
pub use event::{
    responses_authorization_header, responses_ws_beta_header, responses_ws_create_payload,
};
pub(crate) use feeder::spawn_turn_feeder;
pub(crate) use history::{
    History, publish_history_usage, save_ws_snapshot, save_ws_snapshot_raw,
    set_ws_snapshot_reclaimer, unanswered_calls,
};
use lane::*;
pub(crate) use lane::{
    ResponsesWsLane, ResponsesWsRelay, ResponsesWsSuccessor, ResponsesWsTurn, ResponsesWsTurnState,
    UPSTREAM_KIND_HTTP, UPSTREAM_KIND_WEBSOCKET, find_response_id,
};
use open::*;
pub(crate) use open::{
    ResponsesWsTurnSource, TurnOpenError, UpstreamWsTarget, local_warmup_frames, open_turn_source,
};
pub(crate) use pool::WsPool;
pub(crate) use prepared_prefix::{
    CachedInputPrefix, PrefixEncodeTarget, encode_responses_with_prefix_cache,
    ws_turn_prefix_identity,
};
pub(crate) use preserve::PreserveConnection;
pub use preserve::UpstreamCloseFrame;
pub use report::{DispatchInput, DispatchTransport, UpstreamDispatch};
pub(crate) use stored::{StoredParent, StoredScope, StoredTurn, rejects_parent};
pub(crate) use wire::{WireSocket, message_max_bytes};

const RESPONSES_WS_BETA: &str = "responses_websockets=2026-02-06";

/// Key-order independent digest of a routing or cache policy. The config of a transform keeps its
/// JSON insertion order under `preserve_order`.
pub(crate) fn policy_digest(value: &impl serde::Serialize) -> crate::keyed_hash::Digest {
    history::sorted_value_digest(&serde_json::to_value(value).expect("policy JSON"))
}

impl ResponsesOptions {
    pub(crate) fn pooled(self) -> bool {
        self.transport != ResponsesTransport::Http
            && (self.transport == ResponsesTransport::PreferWs
                || self.auto_prefix
                || (self.dialect == ResponsesDialect::Standard && self.min_warm_connections > 0)
                || self.multiplex == Some(true))
    }
}

pub(crate) fn principal(auth: &crate::auth::AuthResult) -> crate::keyed_hash::Digest {
    history::digest(&(
        &auth.tenant_id,
        &auth.user_id,
        &auth.api_key_id,
        auth.internal_source.map(|s| s.request_kind()),
    ))
}

const ID_FIELDS: [&str; 6] = [
    "session_id",
    "thread_id",
    "conversation_id",
    "sessionId",
    "threadId",
    "conversationId",
];

/// The session that the raw body of a WebSocket turn names.
pub(crate) fn body_identity(
    body: &serde_json::Map<String, Value>,
) -> Option<crate::keyed_hash::Digest> {
    let mut hints = Vec::new();
    for name in ID_FIELDS {
        if let Some(id) = body.get(name) {
            hints.push(("", name, history::sorted_value_digest(id)));
        }
        for field in ["client_metadata", "metadata"] {
            if let Some(id) = body.get(field).and_then(|m| m.get(name)) {
                hints.push((field, name, history::sorted_value_digest(id)));
            }
        }
    }
    (!hints.is_empty()).then(|| history::digest(&hints))
}

/// The session that the body of a request names. Most of the names belong to one client and have
/// no typed field.
fn request_identity(request: &Request) -> Option<crate::keyed_hash::Digest> {
    let unknown = request.native.as_ref().map(Native::unknown);
    let mut hints: std::collections::BTreeMap<_, _> = unknown
        .into_iter()
        .flatten()
        .filter(|(path, _)| {
            let member = ["client_metadata.", "metadata."]
                .iter()
                .find_map(|group| path.strip_prefix(group));
            ID_FIELDS.contains(&member.unwrap_or(path))
        })
        .map(|(path, id)| (path, history::sorted_value_digest(id)))
        .collect();
    for name in ID_FIELDS {
        if let Some(id) = request.metadata.get(name) {
            hints.insert(format!("metadata.{name}"), history::sorted_value_digest(id));
        }
    }
    if let Some(id) = &request.session {
        hints.insert("session".to_owned(), history::digest(id));
    }
    (!hints.is_empty()).then(|| history::digest(&hints))
}

pub(crate) fn session_identity(
    headers: &axum::http::HeaderMap,
    session: Option<&str>,
    request: &Request,
) -> Option<crate::keyed_hash::Digest> {
    let mut fields = Vec::new();
    for key in [
        "session_id",
        "session-id",
        "x-session-id",
        "x-client-session-id",
        "x-opencode-session",
        "x-session-affinity",
        "thread-id",
        "thread_id",
        "x-codex-session-id",
        "x-omp-session-id",
        "x-claude-code-session-id",
        "x-opencode-session-id",
        "x-pi-session-id",
        "conversation-id",
        "conversation_id",
        "x-conversation-id",
    ] {
        for value in headers.get_all(key) {
            if !value.as_bytes().is_empty() {
                fields.push((key, value.as_bytes()));
            }
        }
    }
    let hint = request_identity(request);
    // Claude Code hides the session in the name of its user.
    let user = request.metadata.get("user_id").and_then(Value::as_str);
    let anthropic = user
        .or(request.user.as_deref())
        .and_then(|user| user.rsplit_once("_session_"))
        .map(|(_, id)| id)
        .filter(|id| !id.is_empty());
    (session.is_some() || !fields.is_empty() || hint.is_some() || anthropic.is_some())
        .then(|| history::digest(&(session, fields, hint, anthropic)))
}

pub(crate) fn transport_identity(
    headers: &axum::http::HeaderMap,
    session: Option<&str>,
    request: &Request,
) -> Option<crate::keyed_hash::Digest> {
    let session = session_identity(headers, session, request);
    match request.cache.key.as_deref() {
        Some(key) if !key.trim().is_empty() => {
            Some(history::digest(&(session, "prompt_cache_key", key)))
        }
        _ => session,
    }
}

/// Marks a request by the state that its client keeps in `client_metadata`. An upstream of another
/// protocol never sees that member. Keeping this separate from routing also protects cross-lane
/// forks.
pub(crate) fn metadata_signature(request: &Request) -> Option<crate::keyed_hash::Digest> {
    let unknown = request.native.as_ref()?.unknown();
    let stable: std::collections::BTreeMap<String, &Value> = unknown
        .into_iter()
        .filter_map(|(path, value)| {
            Some((path.strip_prefix("client_metadata.")?.to_owned(), value))
        })
        .filter(|(key, _)| !volatile_client_metadata(key))
        .collect();
    let entries = || stable.iter().map(|(key, value)| (key, *value));
    (!stable.is_empty()).then(|| history::sorted_entries_digest(entries()))
}

/// Per-request delivery and telemetry members never change conversation state.
fn volatile_client_metadata(key: &str) -> bool {
    matches!(
        key,
        "turn_id"
            | "x-codex-turn-metadata"
            | "x-codex-turn-state"
            | "x-codex-ws-stream-request-start-ms"
            | "x-client-request-id"
            | "request_id"
    ) || key.starts_with("ws_request_header_")
        || ID_FIELDS.contains(&key)
}

fn stable_client_metadata(value: &Value) -> Option<std::collections::BTreeMap<&String, &Value>> {
    let fields = value.as_object()?;
    let stable: std::collections::BTreeMap<_, _> = fields
        .iter()
        .filter(|(key, _)| !volatile_client_metadata(key))
        .collect();
    (!stable.is_empty()).then_some(stable)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResponsesWsControl {
    Running,
    Interrupt,
    Disconnected,
}

#[derive(Debug)]
pub enum SendCreateError {
    /// Failed before any bytes were handed to the underlying WebSocket transport.
    BeforeWrite(String),
    /// Write started (or transport state is uncertain); delivery cannot be ruled out.
    Uncertain(String),
}

pub struct UpstreamFrame {
    pub text: String,
    pub hot_kind: Option<&'static str>,
    pub parsed: Option<Box<Value>>,
    /// Payload of an upstream binary message; `text` is empty. Only dedicated
    /// sessions surface these, and they are relayed verbatim, never decoded.
    pub binary: Option<bytes::Bytes>,
}

impl UpstreamFrame {
    pub(crate) fn text(text: String) -> Self {
        Self {
            text,
            hot_kind: None,
            parsed: None,
            binary: None,
        }
    }
}

#[async_trait]
pub trait ResponsesWsSession: Send {
    async fn send_text(&mut self, text: String) -> Result<(), String>;
    async fn send_create(
        &mut self,
        text: String,
        write_timeout: Duration,
    ) -> Result<(), SendCreateError> {
        match timeout(write_timeout, self.send_text(text)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(err)) => Err(SendCreateError::Uncertain(err)),
            Err(_) => Err(SendCreateError::Uncertain(
                "upstream WebSocket write timed out".into(),
            )),
        }
    }
    async fn next_text(&mut self) -> Result<Option<String>, String>;
    /// Receive decoder text and, when the mux already inspected the frame,
    /// transfer its hot-event tag or parsed object to avoid scanning/parsing twice.
    async fn next_frame(&mut self) -> Result<Option<UpstreamFrame>, String> {
        Ok(self.next_text().await?.map(UpstreamFrame::text))
    }
    async fn close(&mut self);
    /// `x-codex-turn-state` returned in the `101` response headers (WS2b).
    fn handshake_turn_state(&self) -> Option<String> {
        None
    }
    /// How the dedicated upstream transport ended, once it ended. Streams of a
    /// shared mux hub never report the hub's close as their own.
    fn take_close_frame(&mut self) -> Option<UpstreamCloseFrame> {
        None
    }
}

pub(super) fn write_timeout(timeout_ms: u64, payload_bytes: usize) -> Duration {
    let base_ms = timeout_ms.max(1);
    // Allow ~15 ms per KiB (~64 KiB/s floor) for multi-MiB payloads over high-RTT links.
    let size_ms = (payload_bytes as u64).saturating_mul(15) / 1024;
    Duration::from_millis(base_ms.saturating_add(size_ms).min(600_000))
}

// Track outstanding bytes across reloads. Lowering a limit blocks further
// reservations until the old frames drain, without revoking their storage.
use crate::resources::memory::{self, Charge, Kind};

pub(crate) struct ByteCharge {
    used: &'static std::sync::atomic::AtomicUsize,
    bytes: usize,
    _charge: Charge,
}

pub(crate) fn queue_credit(n: usize) -> Option<ByteCharge> {
    static USED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    ByteCharge::for_kind(
        Kind::Work,
        &USED,
        n,
        crate::runtime_settings::current().responses_ws_shared_queue_max_bytes,
    )
}

pub(super) async fn wait_upstream_send_credit(n: usize) -> Option<ByteCharge> {
    static USED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    loop {
        let max = crate::runtime_settings::current().responses_ws_shared_queue_max_bytes;
        if n > max.min(memory::limit()) {
            return None;
        }
        let notified = memory::RELEASED.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if let Some(charge) = ByteCharge::for_kind(Kind::Work, &USED, n, max) {
            return Some(charge);
        }
        notified.await;
    }
}

pub(crate) fn resident_value(value: &Value) -> usize {
    match value {
        Value::Object(m) => {
            m.iter()
                .map(|(k, v)| k.capacity() + 96 + resident_value(v))
                .sum::<usize>()
                + 640
        }
        Value::Array(a) => {
            a.capacity() * size_of::<Value>() + a.iter().map(resident_value).sum::<usize>()
        }
        Value::String(s) => s.capacity(),
        Value::Number(_) => 32,
        _ => 0,
    }
}

impl ByteCharge {
    fn reserve(
        used: &'static std::sync::atomic::AtomicUsize,
        n: usize,
        max: usize,
    ) -> Option<Self> {
        Self::for_kind(Kind::Cache, used, n, max)
    }

    fn for_kind(
        kind: Kind,
        used: &'static std::sync::atomic::AtomicUsize,
        n: usize,
        max: usize,
    ) -> Option<Self> {
        use std::sync::atomic::Ordering::Relaxed;
        used.try_update(Relaxed, Relaxed, |x| x.checked_add(n).filter(|v| *v <= max))
            .ok()?;
        let Some(charge) = Charge::reserve(kind, n) else {
            used.fetch_sub(n, Relaxed);
            return None;
        };
        Some(Self {
            used,
            bytes: n,
            _charge: charge,
        })
    }
}

impl Drop for ByteCharge {
    fn drop(&mut self) {
        self.used
            .fetch_sub(self.bytes, std::sync::atomic::Ordering::Relaxed);
    }
}
