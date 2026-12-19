use super::*;

use crate::payload::Snapshot;
use crate::upstream_websocket::ResponsesWsTurnState;
use std::collections::VecDeque;
use std::sync::Weak;

struct HistoryEntry {
    scope: String,
    nodes: StoredNodes,
    inserted_at: Instant,
}

#[derive(Clone)]
struct StoredNodes {
    input: Snapshot,
    output: Snapshot,
    count: usize,
}

impl StoredNodes {
    fn bytes(&self) -> usize {
        self.input.len() + self.output.len()
            - if self.input.len() == 2 || self.output.len() == 2 {
                2
            } else {
                1
            }
    }

    async fn load(&self) -> Option<Vec<urp::Node>> {
        let input_bytes = self.input.read_bytes().ok()?;
        let mut input = urp::decode_lossless_nodes(&input_bytes)?;
        let output_bytes = self.output.read_bytes().ok()?;
        input.extend(urp::decode_lossless_nodes(&output_bytes)?);
        Some(input)
    }
}

#[derive(Default)]
pub(crate) struct ResponseHistoryStore {
    entries: HashMap<String, HistoryEntry>,
    order: VecDeque<String>,
    bytes: usize,
    limits: Option<(usize, usize)>,
    ws_turn_states: HashMap<String, Weak<ResponsesWsTurnState>>,
}

impl ResponseHistoryStore {
    fn pop(&mut self) {
        if let Some(id) = self.order.pop_front()
            && let Some(old) = self.entries.remove(&id)
        {
            self.bytes -= old.nodes.bytes();
        }
    }

    pub(crate) fn cleanup(&mut self) {
        let settings = crate::runtime_settings::current();
        let ttl = Duration::from_secs(settings.response_history_ttl_secs as u64);
        let limits = (
            settings.response_history_max_items,
            settings.response_history_max_entry_bytes,
        );
        if self.limits != Some(limits) {
            self.limits = Some(limits);
            self.entries.retain(|_, entry| {
                entry.nodes.count <= limits.0 && entry.nodes.bytes() <= limits.1
            });
            self.order.retain(|id| self.entries.contains_key(id));
            self.bytes = self.entries.values().map(|entry| entry.nodes.bytes()).sum();
        }
        while self.entries.len() > settings.response_history_max_entries
            || self.bytes > settings.response_history_max_bytes
            || self
                .order
                .front()
                .is_some_and(|k| self.entries[k].inserted_at.elapsed() >= ttl)
        {
            self.pop();
        }
        if self.ws_turn_states.len() > 256 {
            self.ws_turn_states.retain(|_, w| w.strong_count() > 0);
        }
    }

    // IDs come from the upstream (or a minted fallback) and are unique only per
    // upstream. The first scope that commits an ID owns it; a later commit in
    // that scope replaces its own entry.
    fn insert(&mut self, id: String, scope: String, nodes: StoredNodes) {
        let settings = crate::runtime_settings::current();
        if nodes.count > settings.response_history_max_items
            || nodes.bytes() > settings.response_history_max_entry_bytes
        {
            return;
        }
        match self.entries.get(&id) {
            Some(existing) if existing.scope != scope => return,
            Some(_) => {
                if let Some(old) = self.entries.remove(&id) {
                    self.bytes -= old.nodes.bytes();
                }
                self.order.retain(|key| key != &id);
            }
            None => {}
        }
        self.bytes += nodes.bytes();
        self.order.push_back(id.clone());
        self.entries.insert(
            id,
            HistoryEntry {
                scope,
                nodes,
                inserted_at: Instant::now(),
            },
        );
        self.cleanup();
    }
}

fn bind_media_meta(
    metadata: &mut urp::MediaMetadata,
    key: Option<&str>,
    bindings: &HashMap<String, urp::MediaResource>,
) -> AppResult<()> {
    let Some(bound) = key.and_then(|k| bindings.get(k)) else {
        return Ok(());
    };
    if let Some(existing) = metadata.resource.as_ref()
        && !urp::media::resource_matches_scope(existing, bound)
    {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "incompatible_file_reference",
            "The file reference cannot be used with this provider or credential scope.",
        ));
    }
    metadata.resource = Some(bound.clone());
    Ok(())
}

fn image_resource_key(source: &urp::ImageSource) -> Option<&str> {
    match source {
        urp::ImageSource::FileId { file_id, .. } => Some(file_id.as_str()),
        urp::ImageSource::Url { url, .. } if urp::media::resource_for_url(url).is_some() => {
            Some(url.as_str())
        }
        _ => None,
    }
}

fn file_resource_key(source: &urp::FileSource) -> Option<&str> {
    match source {
        urp::FileSource::FileId { file_id } => Some(file_id.as_str()),
        urp::FileSource::Url { url } if urp::media::resource_for_url(url).is_some() => {
            Some(url.as_str())
        }
        _ => None,
    }
}

/// Applies verified WS `Transcript` / `item_reference` media resource bindings
/// onto decoded `req.input` nodes before route selection validates them (P1 #3).
fn apply_ws_resource_bindings(
    nodes: &mut [urp::Node],
    bindings: &HashMap<String, urp::MediaResource>,
) -> AppResult<()> {
    if bindings.is_empty() {
        return Ok(());
    }
    for node in nodes {
        match node {
            urp::Node::Image {
                source, metadata, ..
            } => {
                bind_media_meta(metadata, image_resource_key(source), bindings)?;
            }
            urp::Node::File {
                source, metadata, ..
            } => {
                bind_media_meta(metadata, file_resource_key(source), bindings)?;
            }
            urp::Node::Audio {
                source: urp::AudioSource::Url { url },
                metadata,
                ..
            } if urp::media::resource_for_url(url).is_some() => {
                bind_media_meta(metadata, Some(url.as_str()), bindings)?;
            }
            urp::Node::ToolResult { content, .. } => {
                for part in content {
                    let (key, metadata) = match part {
                        urp::ToolResultContent::Image {
                            source, metadata, ..
                        } => (image_resource_key(source), metadata),
                        urp::ToolResultContent::File {
                            source, metadata, ..
                        } => (file_resource_key(source), metadata),
                        _ => continue,
                    };
                    bind_media_meta(metadata, key, bindings)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

// Never retain request-local spool markers across requests.
fn safe_nodes(bytes: &[u8]) -> bool {
    !crate::payload::contains_spool_marker_bytes(bytes)
}

fn invalid(message: &str, param: &str, code: &str) -> AppError {
    let mut error = AppError::new(StatusCode::BAD_REQUEST, code, message);
    error.param = Some(param.to_string());
    error
}

fn compute_http_scope(
    auth: &crate::auth::AuthResult,
    headers: &HeaderMap,
    extra_body: &HashMap<String, Value>,
) -> String {
    let session = extract_client_session_id(headers);
    let identity =
        crate::upstream_websocket::transport_identity(headers, session.as_deref(), extra_body);
    hex::encode(crate::upstream_websocket::policy_digest(&(
        &auth.tenant_id,
        &auth.user_id,
        &auth.api_key_id,
        auth.internal_source.map(|source| source.request_kind()),
        identity,
    )))
}

async fn prepend_previous_response(
    state: &AppState,
    req: &mut urp::UrpRequest,
    previous: &Value,
    is_ws: bool,
    scope: &str,
) -> AppResult<()> {
    let id = previous.as_str().ok_or_else(|| {
        invalid(
            "previous_response_id must be a string",
            "previous_response_id",
            "invalid_request",
        )
    })?;
    if req
        .extra_body
        .get("conversation")
        .is_some_and(|value| !value.is_null())
    {
        return Err(invalid(
            "conversation and previous_response_id are mutually exclusive",
            "previous_response_id",
            "invalid_request",
        ));
    }
    let missing = || {
        invalid(
            "the previous response is not available",
            "previous_response_id",
            "previous_response_not_found",
        )
    };
    if is_ws {
        return Err(missing());
    }
    let entry = {
        let mut cache = state.response_history.lock().await;
        cache.cleanup();
        cache
            .entries
            .get(id)
            .filter(|entry| entry.scope == scope)
            .map(|entry| entry.nodes.clone())
    }
    .ok_or_else(missing)?;
    let mut nodes = entry.load().await.ok_or_else(missing)?;
    // Replay before the new input, not before the current turn's instruction prefix.
    let prefix = req
        .input
        .iter()
        .take_while(|node| node.is_responses_instruction())
        .count();
    let history_len = nodes.len();
    nodes.append(&mut req.input);
    nodes[..history_len + prefix].rotate_right(prefix);
    req.input = nodes;
    Ok(())
}

pub(super) async fn prepare(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    req: &mut urp::UrpRequest,
    ws_turn: Option<&crate::upstream_websocket::ResponsesWsTurn>,
    headers: &HeaderMap,
) -> AppResult<()> {
    if ws_turn.is_some_and(|turn| turn.principal != crate::upstream_websocket::principal(auth)) {
        return Err(invalid(
            "connection principal changed",
            "authorization",
            "invalid_request",
        ));
    }
    // WebSocket lineage is resolved inside the authenticated connection before
    // URP decode. Never consult the HTTP cache or derive a second scope for it.
    let scope = if ws_turn.is_some() {
        String::new()
    } else {
        compute_http_scope(auth, headers, &req.extra_body)
    };
    req.context.reset_response_parent =
        req.extra_body.get("previous_response_id") == Some(&Value::Null);
    let previous = req
        .extra_body
        .remove("previous_response_id")
        .unwrap_or(Value::Null);
    if !previous.is_null() {
        prepend_previous_response(state, req, &previous, ws_turn.is_some(), &scope).await?;
    }
    let (store, explicit_store) = match req.extra_body.remove("store") {
        None | Some(Value::Null) => (true, None),
        Some(Value::Bool(store)) => (store, Some(store)),
        _ => {
            return Err(invalid(
                "store must be a boolean",
                "store",
                "invalid_request",
            ));
        }
    };
    req.extra_body.insert(
        "store".to_string(),
        Value::Bool(explicit_store.unwrap_or(false)),
    );
    // WS19: the minted id is only a fallback for a response without an
    // upstream id. A WebSocket turn reports its internal handle and the
    // connection-local lineage the handler resolved before removing the field.
    let (id, previous_response_id) = match ws_turn {
        Some(turn) => (
            turn.public_response_id.clone(),
            turn.previous_response_id.clone(),
        ),
        None => (
            format!("resp_monoize_{}", uuid::Uuid::new_v4().simple()),
            previous.as_str().map(str::to_owned),
        ),
    };
    if let Some(turn) = ws_turn {
        apply_ws_resource_bindings(&mut req.input, &turn.resource_bindings)?;
        let mut store = state.response_history.lock().await;
        if store.ws_turn_states.len() > 256 {
            store.ws_turn_states.retain(|_, w| w.strong_count() > 0);
        }
        store
            .ws_turn_states
            .insert(turn.public_response_id.clone(), Arc::downgrade(&turn.state));
    }
    req.context.response_history = Some(urp::ResponseHistoryContext {
        id,
        scope,
        store,
        previous_response_id,
    });
    Ok(())
}

#[derive(Clone)]
pub(super) struct HistoryContext {
    cache: Arc<Mutex<ResponseHistoryStore>>,
    id: String,
    scope: String,
    store: bool,
    previous: Option<String>,
    input: Option<(Snapshot, usize)>,
    model: String,
    downstream: DownstreamProtocol,
    resource_scope: Option<urp::MediaResource>,
    ws_turn_state: Option<Weak<ResponsesWsTurnState>>,
    /// The public id resolved from the stream's `ResponseStart`.
    public_id: std::sync::OnceLock<String>,
}

impl HistoryContext {
    pub(super) async fn from_request(
        state: &AppState,
        req: &urp::UrpRequest,
        downstream: DownstreamProtocol,
    ) -> Option<Self> {
        let context = req.context.response_history.as_ref()?;
        let store = context.store;
        let mut input = None;
        let ws_turn_state = if context.scope.is_empty() {
            state
                .response_history
                .lock()
                .await
                .ws_turn_states
                .remove(&context.id)
        } else {
            None
        };
        // WS public IDs are connection-local even when store defaults to true.
        if store && !context.scope.is_empty() {
            let settings = crate::runtime_settings::current();
            let nodes: Vec<_> = req
                .input
                .iter()
                .filter(|node| !node.is_responses_instruction())
                .collect();
            if nodes.len() <= settings.response_history_max_items
                && let Ok(bytes) = urp::encode_lossless_nodes(&nodes)
                && bytes.len() <= settings.response_history_max_entry_bytes
                && safe_nodes(&bytes)
            {
                input = Some((Snapshot::in_memory(bytes), nodes.len()));
            }
        }
        Some(Self {
            cache: state.response_history.clone(),
            id: context.id.clone(),
            scope: context.scope.clone(),
            store,
            previous: context.previous_response_id.clone(),
            input,
            model: req.model.clone(),
            downstream,
            resource_scope: None,
            ws_turn_state,
            public_id: std::sync::OnceLock::new(),
        })
    }

    /// The client-visible id of a response whose upstream id is `upstream`:
    /// an alias the WebSocket handler set, else the upstream id, else the
    /// minted fallback. WebSocket turns learn the result.
    fn resolve_public_id(&self, upstream: &str) -> String {
        let ws_state = self.ws_turn_state.as_ref().and_then(Weak::upgrade);
        if let Some(public) = ws_state.as_ref().and_then(|s| s.public_response_id()) {
            return public;
        }
        let id = if upstream.is_empty() {
            self.id.clone()
        } else {
            upstream.to_owned()
        };
        if let Some(state) = ws_state {
            state.set_public_response_id(id.clone());
        }
        id
    }

    pub(super) fn with_resource_scope(mut self, scope: Option<urp::MediaResource>) -> Self {
        if let Some(ws_state) = self.ws_turn_state.as_ref().and_then(Weak::upgrade) {
            ws_state.set_resource_scope(scope.clone());
        }
        self.resource_scope = scope;
        self
    }

    /// The client view of the parent and `store`. A native Responses object rewrites only the
    /// members its upstream sent; a synthesized object carries both.
    fn decorate_extra(&self, extra: &mut HashMap<String, Value>) {
        let native = extra.contains_key(urp::RESPONSES_STREAM_START_SOURCE_EXTRA_KEY)
            || extra.contains_key(urp::RESPONSES_RESPONSE_SOURCE_EXTRA_KEY);
        if !native || extra.contains_key("previous_response_id") {
            extra.insert("previous_response_id".to_string(), json!(self.previous));
        }
        if !native || extra.contains_key("store") {
            extra.insert("store".to_string(), Value::Bool(self.store));
        }
    }

    pub(super) async fn retain_response(&self, response: &urp::UrpResponse) {
        let Some((input, count)) = &self.input else {
            return;
        };
        let successful = response.outcome.as_ref().map_or(
            !matches!(response.finish_reason, Some(urp::FinishReason::Other)),
            |outcome| {
                matches!(
                    outcome.status,
                    urp::ResponseStatus::Completed | urp::ResponseStatus::Incomplete
                )
            },
        );
        if !successful {
            return;
        }
        if encode_response_for_downstream(self.downstream, response, &self.model).is_err() {
            return;
        }
        let mut output = response.output.clone();
        let Ok(resources) = urp::media::resources(&output) else {
            return;
        };
        if !resources.is_empty() {
            let Some(scope) = &self.resource_scope else {
                return;
            };
            if resources
                .iter()
                .any(|resource| !urp::media::resource_matches_scope(resource, scope))
            {
                return;
            }
            urp::media::bind_resources(&mut output, scope);
        }
        let count = count + output.len();
        let limits = crate::runtime_settings::current();
        if count > limits.response_history_max_items {
            return;
        }
        let output_refs: Vec<&urp::Node> = output.iter().collect();
        let Ok(bytes) = urp::encode_lossless_nodes(&output_refs) else {
            return;
        };
        if input.len() + bytes.len() > limits.response_history_max_entry_bytes + 2
            || !safe_nodes(&bytes)
        {
            return;
        }
        drop(output);
        let output = Snapshot::in_memory(bytes);
        let nodes = StoredNodes {
            input: input.clone(),
            output,
            count,
        };
        let id = if response.id.is_empty() {
            self.id.clone()
        } else {
            response.id.clone()
        };
        self.cache
            .lock()
            .await
            .insert(id, self.scope.clone(), nodes);
    }

    pub(super) fn decorate_response(&self, resp: &mut urp::UrpResponse) {
        resp.id = self.resolve_public_id(&resp.id);
        self.decorate_extra(&mut resp.extra_body);
    }

    /// Decorates a single stream event in place for the fused streaming loop,
    /// returning the terminal `UrpResponse` to commit if history retention applies.
    pub(super) fn decorate_stream_event(
        &self,
        event: &mut urp::UrpStreamEvent,
    ) -> Option<urp::UrpResponse> {
        match event {
            urp::UrpStreamEvent::ResponseStart { id, extra_body, .. } => {
                *id = self.resolve_public_id(id);
                let _ = self.public_id.set(id.clone());
                self.decorate_extra(extra_body);
                None
            }
            urp::UrpStreamEvent::ResponseDone {
                outcome,
                output,
                finish_reason,
                extra_body,
                ..
            } => {
                let terminal = self.input.as_ref().map(|_| urp::UrpResponse {
                    outcome: outcome.clone(),
                    id: self.public_id.get().unwrap_or(&self.id).clone(),
                    model: self.model.clone(),
                    created_at: None,
                    output: output.iter().map(|entry| entry.node.clone()).collect(),
                    finish_reason: *finish_reason,
                    usage: None,
                    extra_body: extra_body.clone(),
                });
                self.decorate_extra(extra_body);
                terminal
            }
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) async fn forward_stream(
        self,
        mut rx: mpsc::Receiver<urp::UrpStreamEvent>,
        tx: mpsc::Sender<urp::UrpStreamEvent>,
    ) -> Option<urp::UrpResponse> {
        let mut terminal = None;
        while let Some(mut event) = rx.recv().await {
            if let Some(done) = self.decorate_stream_event(&mut event) {
                terminal = Some(done);
            }
            if tx.send(event).await.is_err() {
                break;
            }
        }
        terminal
    }
}

pub(super) fn is_managed(req: &urp::UrpRequest) -> bool {
    req.context.response_history.is_some()
}

#[cfg(test)]
#[path = "responses_history_tests.rs"]
mod media_history_tests;
