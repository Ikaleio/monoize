use super::*;

struct HistoryEntry {
    scope: String,
    nodes: Vec<urp::Node>,
    bytes: usize,
    inserted_at: Instant,
}

#[derive(Default)]
pub(crate) struct ResponseHistoryStore {
    entries: HashMap<String, HistoryEntry>,
    bytes: usize,
}

impl ResponseHistoryStore {
    pub(crate) fn cleanup(&mut self) {
        let settings = crate::runtime_settings::current();
        let ttl = Duration::from_secs(settings.response_history_ttl_secs as u64);
        self.entries.retain(|_, entry| {
            entry.inserted_at.elapsed() < ttl
                && entry.nodes.len() <= settings.response_history_max_items
                && entry.bytes <= settings.response_history_max_entry_bytes
        });
        self.bytes = self.entries.values().map(|entry| entry.bytes).sum();
    }

    fn insert(&mut self, id: String, scope: String, nodes: Vec<urp::Node>) {
        let settings = crate::runtime_settings::current();
        if nodes.len() > settings.response_history_max_items {
            return;
        }
        self.cleanup();
        let Ok(value) = serde_json::to_value(&nodes) else {
            return;
        };
        if crate::payload::contains_large(&value) {
            return;
        }
        let bytes = crate::upstream::serialized_json_len(&value);
        if bytes > settings.response_history_max_entry_bytes {
            return;
        }
        if let Some(previous) = self.entries.remove(&id) {
            self.bytes -= previous.bytes;
        }
        while self.entries.len() >= settings.response_history_max_entries
            || self.bytes + bytes > settings.response_history_max_bytes
        {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.inserted_at)
                .map(|(id, _)| id.clone());
            let Some(oldest) = oldest else { break };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.bytes -= entry.bytes;
            }
        }
        self.bytes += bytes;
        self.entries.insert(
            id,
            HistoryEntry {
                scope,
                nodes,
                bytes,
                inserted_at: Instant::now(),
            },
        );
    }
}

fn invalid(message: &str, param: &str, code: &str) -> AppError {
    let mut error = AppError::new(StatusCode::BAD_REQUEST, code, message);
    error.param = Some(param.to_string());
    error
}

pub(super) async fn prepare(
    state: &AppState,
    auth: &crate::auth::AuthResult,
    req: &mut urp::UrpRequest,
    ws_turn: Option<&crate::upstream_websocket::ResponsesWsTurn>,
) -> AppResult<()> {
    let scope = json!([
        auth.tenant_id,
        auth.api_key_id,
        auth.internal_source.map(|source| source.request_kind())
    ])
    .to_string();
    req.context.reset_response_parent =
        req.extra_body.get("previous_response_id") == Some(&Value::Null);
    let previous = req
        .extra_body
        .remove("previous_response_id")
        .unwrap_or(Value::Null);
    if !previous.is_null() {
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
        let mut cache = state.response_history.lock().await;
        cache.cleanup();
        let mut nodes = cache
            .entries
            .get(id)
            .filter(|entry| entry.scope == scope)
            .map(|entry| entry.nodes.clone())
            .ok_or_else(|| {
                invalid(
                    "the previous response is not available",
                    "previous_response_id",
                    "previous_response_not_found",
                )
            })?;
        nodes.append(&mut req.input);
        req.input = nodes;
    }
    let store = match req.extra_body.remove("store") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(store)) => store,
        _ => {
            return Err(invalid(
                "store must be a boolean",
                "store",
                "invalid_request",
            ));
        }
    };
    req.extra_body
        .insert("store".to_string(), Value::Bool(false));
    // WS19: a WebSocket turn reports its pre-allocated public id and the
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
    input: Vec<urp::Node>,
    model: String,
    downstream: DownstreamProtocol,
    resource_scope: Option<urp::MediaResource>,
}

impl HistoryContext {
    pub(super) fn from_request(
        state: &AppState,
        req: &urp::UrpRequest,
        downstream: DownstreamProtocol,
    ) -> Option<Self> {
        let context = req.context.response_history.as_ref()?;
        let store = context.store;
        let mut input = if store { req.input.clone() } else { Vec::new() };
        input.retain_mut(|node| {
            node.extra_body_mut()
                .get(urp::RESPONSES_INSTRUCTION_NODE_EXTRA_KEY)
                .and_then(Value::as_bool)
                != Some(true)
        });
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
        })
    }

    pub(super) fn with_resource_scope(mut self, scope: Option<urp::MediaResource>) -> Self {
        self.resource_scope = scope;
        self
    }

    fn decorate_extra(&self, extra: &mut HashMap<String, Value>) {
        extra.insert("previous_response_id".to_string(), json!(self.previous));
        extra.insert("store".to_string(), Value::Bool(self.store));
    }

    pub(super) async fn retain_response(&self, response: &urp::UrpResponse) {
        if !self.store {
            return;
        }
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
        let mut nodes = self.input.clone();
        nodes.extend(output);
        self.cache
            .lock()
            .await
            .insert(self.id.clone(), self.scope.clone(), nodes);
    }

    pub(super) fn decorate_response(&self, resp: &mut urp::UrpResponse) {
        resp.id = self.id.clone();
        self.decorate_extra(&mut resp.extra_body);
    }

    pub(super) async fn forward_stream(
        self,
        mut rx: mpsc::Receiver<urp::UrpStreamEvent>,
        tx: mpsc::Sender<urp::UrpStreamEvent>,
    ) -> Option<urp::UrpResponse> {
        let mut terminal = None;
        while let Some(mut event) = rx.recv().await {
            match &mut event {
                urp::UrpStreamEvent::ResponseStart { id, extra_body, .. } => {
                    *id = self.id.clone();
                    self.decorate_extra(extra_body);
                }
                urp::UrpStreamEvent::ResponseDone {
                    outcome,
                    output,
                    finish_reason,
                    extra_body,
                    ..
                } => {
                    terminal = Some(urp::UrpResponse {
                        outcome: outcome.clone(),
                        id: self.id.clone(),
                        model: self.model.clone(),
                        created_at: None,
                        output: output.iter().map(|entry| entry.node.clone()).collect(),
                        finish_reason: *finish_reason,
                        usage: None,
                        extra_body: extra_body.clone(),
                    });
                    self.decorate_extra(extra_body);
                }
                _ => {}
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
mod media_history_tests {
    use super::*;

    fn resource(provider: &str) -> urp::MediaResource {
        urp::MediaResource {
            protocol: urp::ProviderProtocol::Responses,
            provider_id: Some(provider.into()),
            channel_id: Some(format!("channel-{provider}")),
            credential_scope: Some(format!("credential-{provider}")),
        }
    }

    fn context(input: Vec<urp::Node>) -> HistoryContext {
        HistoryContext {
            cache: Arc::new(Mutex::new(ResponseHistoryStore::default())),
            id: "resp_history_test".into(),
            scope: "tenant".into(),
            store: true,
            previous: None,
            input,
            model: "test-model".into(),
            downstream: DownstreamProtocol::Responses,
            resource_scope: Some(resource("A")),
        }
    }

    fn file_input() -> urp::Node {
        serde_json::from_value(json!({"type":"file","role":"user",
            "source":{"type":"file_id","file_id":"file-input"},
            "metadata":{"resource":resource("A")}}))
        .unwrap()
    }

    fn file_output(scope: Option<urp::MediaResource>) -> urp::Node {
        let scope = scope.unwrap_or(urp::MediaResource {
            protocol: urp::ProviderProtocol::Responses,
            provider_id: None,
            channel_id: None,
            credential_scope: None,
        });
        serde_json::from_value(json!({"type":"tool_result","call_id":"call-1","name":"document",
            "tool_type":"function","is_error":false,"content":[{"type":"file",
                "source":{"type":"file_id","file_id":"file-output"},"metadata":{"resource":scope}}]})).unwrap()
    }

    fn response(output: Vec<urp::Node>) -> urp::UrpResponse {
        urp::UrpResponse {
            outcome: None,
            id: "upstream-id".into(),
            model: "test-model".into(),
            created_at: None,
            output,
            finish_reason: Some(urp::FinishReason::Stop),
            usage: None,
            extra_body: HashMap::new(),
        }
    }

    fn invalid_audio() -> urp::Node {
        serde_json::from_value(json!({"type":"audio","role":"assistant",
            "source":{"type":"base64","media_type":"audio/wav","data":"YXVkaW8="}}))
        .unwrap()
    }

    #[tokio::test]
    async fn retained_input_and_output_keep_the_successful_resource_scope() {
        let history = context(vec![file_input()]);
        let mut resp = response(vec![file_output(None)]);
        history.decorate_response(&mut resp);
        history.retain_response(&resp).await;
        let cache = history.cache.lock().await;
        let entry = cache.entries.get(&history.id).unwrap();
        let resources = urp::media::resources(&entry.nodes).unwrap();
        assert_eq!(resources.len(), 2);
        for scope in &resources {
            assert!(urp::media::resource_matches_scope(scope, &resource("A")));
            assert!(!urp::media::resource_matches_scope(scope, &resource("B")));
            assert_eq!(scope.credential_scope, resource("A").credential_scope);
        }
        assert_eq!(resp.id, history.id);
        assert_eq!(resp.extra_body["store"], true);
    }

    #[tokio::test]
    async fn output_scope_is_never_rebound_to_the_successful_attempt() {
        let history = context(vec![file_input()]);
        let mut resp = response(vec![file_output(Some(resource("B")))]);
        history.decorate_response(&mut resp);
        history.retain_response(&resp).await;
        assert!(history.cache.lock().await.entries.is_empty());
        assert_eq!(
            urp::media::resources(&resp.output).unwrap(),
            vec![resource("B")]
        );
    }

    #[tokio::test]
    async fn invalid_output_is_decorated_without_retention() {
        let history = context(vec![file_input()]);
        let mut resp = response(vec![invalid_audio()]);
        history.decorate_response(&mut resp);
        history.retain_response(&resp).await;
        assert_eq!(resp.id, history.id);
        assert_eq!(resp.extra_body["store"], true);
        assert!(history.cache.lock().await.entries.is_empty());
    }

    #[tokio::test]
    async fn compound_document_input_scope_survives_history_retention() {
        let mut input = urp::decode::anthropic::decode_request(&json!({
            "model":"test-model", "messages":[{"role":"user", "content":[
                {"type":"document", "source":{"type":"content", "content":[
                    {"type":"image", "source":{"type":"file", "file_id":"file-nested"}}
                ]}}
            ]}]
        }))
        .unwrap()
        .input;
        let scope_a = urp::MediaResource {
            protocol: urp::ProviderProtocol::Messages,
            ..resource("A")
        };
        let scope_b = urp::MediaResource {
            protocol: urp::ProviderProtocol::Messages,
            ..resource("B")
        };
        urp::media::bind_resources(&mut input, &scope_a);
        let history = context(input).with_resource_scope(Some(scope_a.clone()));
        history
            .retain_response(&response(vec![urp::Node::assistant_text("done")]))
            .await;
        let cache = history.cache.lock().await;
        let resources = urp::media::resources(&cache.entries[&history.id].nodes).unwrap();
        assert_eq!(resources.len(), 1);
        assert!(urp::media::resource_matches_scope(&resources[0], &scope_a));
        assert!(!urp::media::resource_matches_scope(&resources[0], &scope_b));
    }

    #[tokio::test]
    async fn live_stream_commits_only_after_successful_encoding() {
        for invalid_early in [false, true] {
            let history = context(vec![file_input()]);
            let done = urp::Node::assistant_text("done");
            let (tx, rx) = mpsc::channel(8);
            tx.send(urp::UrpStreamEvent::ResponseStart {
                id: "upstream-id".into(),
                model: "test-model".into(),
                created_at: None,
                usage: None,
                extra_body: HashMap::new(),
            })
            .await
            .unwrap();
            // The terminal snapshot omits the failing streamed node (STR-8e), so only the
            // downstream encoding result decides retention.
            if invalid_early {
                let node = invalid_audio();
                tx.send(urp::UrpStreamEvent::NodeStart {
                    node_index: 0,
                    header: urp::NodeHeader::from(&node),
                    extra_body: HashMap::new(),
                })
                .await
                .unwrap();
                tx.send(urp::UrpStreamEvent::NodeDone {
                    node_index: 0,
                    node,
                    usage: None,
                    extra_body: HashMap::new(),
                })
                .await
                .unwrap();
            }
            tx.send(urp::UrpStreamEvent::ResponseDone {
                outcome: None,
                output: vec![urp::TerminalNode::unannounced(done)],
                finish_reason: Some(urp::FinishReason::Stop),
                usage: None,
                extra_body: HashMap::new(),
            })
            .await
            .unwrap();
            drop(tx);
            let (history_tx, history_rx) = mpsc::channel(8);
            let pending = history
                .clone()
                .forward_stream(rx, history_tx)
                .await
                .unwrap();
            assert!(history.cache.lock().await.entries.is_empty());
            let (wire_tx, _wire_rx) = mpsc::channel(64);
            let result = urp::stream_encode::encode_urp_stream(
                DownstreamProtocol::Responses,
                history_rx,
                wire_tx,
                urp::stream_encode::StreamEncodeOptions {
                    logical_model: "test-model".into(),
                    sse_max_frame_length: None,
                    mask_sensitive_info: false,
                    chat_include_usage: false,
                    responses_request_echo: None,
                    started_at: Instant::now(),
                    replay_reasoning_duration_secs: None,
                },
            )
            .await;
            if result.is_ok() {
                history.retain_response(&pending).await;
            }
            assert_eq!(result.is_err(), invalid_early);
            assert_eq!(history.cache.lock().await.entries.is_empty(), invalid_early);
        }
    }
}
