use super::*;

fn resource(provider: &str) -> urp::MediaResource {
    urp::MediaResource {
        protocol: urp::ProviderProtocol::Responses,
        provider_id: Some(provider.into()),
        channel_id: Some(format!("channel-{provider}")),
        credential_scope: Some(format!("credential-{provider}")),
    }
}

async fn context(input: Vec<urp::Node>) -> HistoryContext {
    let refs: Vec<&urp::Node> = input.iter().collect();
    let bytes = urp::encode_lossless_nodes(&refs).unwrap();
    HistoryContext {
        cache: Arc::new(Mutex::new(ResponseHistoryStore::default())),
        id: "resp_history_test".into(),
        scope: "tenant".into(),
        store: true,
        previous: None,
        input: Some((Snapshot::in_memory(bytes), input.len())),
        model: "test-model".into(),
        downstream: DownstreamProtocol::Responses,
        resource_scope: Some(resource("A")),
        ws_turn_state: None,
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
    serde_json::from_value(
        json!({"type":"tool_result","call_id":"call-1","name":"document",
        "tool_type":"function","is_error":false,"content":[{"type":"file",
            "source":{"type":"file_id","file_id":"file-output"},"metadata":{"resource":scope}}]}),
    )
    .unwrap()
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
    let history = context(vec![file_input()]).await;
    let mut resp = response(vec![file_output(None)]);
    history.decorate_response(&mut resp);
    history.retain_response(&resp).await;
    let cache = history.cache.lock().await;
    let entry = cache.entries.get(&history.id).unwrap();
    let resources = urp::media::resources(&entry.nodes.load().await.unwrap()).unwrap();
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
    let history = context(vec![file_input()]).await;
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
    let history = context(vec![file_input()]).await;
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
    let history = context(input)
        .await
        .with_resource_scope(Some(scope_a.clone()));
    history
        .retain_response(&response(vec![urp::Node::assistant_text("done")]))
        .await;
    let cache = history.cache.lock().await;
    let resources =
        urp::media::resources(&cache.entries[&history.id].nodes.load().await.unwrap()).unwrap();
    assert_eq!(resources.len(), 1);
    assert!(urp::media::resource_matches_scope(&resources[0], &scope_a));
    assert!(!urp::media::resource_matches_scope(&resources[0], &scope_b));
}

#[tokio::test]
async fn live_stream_commits_only_after_successful_encoding() {
    for invalid_early in [false, true] {
        let history = context(vec![file_input()]).await;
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

#[tokio::test]
async fn history_retains_colliding_reasoning_and_tool_result_extras_and_rejects_spool_markers() {
    let mut reasoning = urp::Node::Reasoning {
        metadata: urp::ReasoningMetadata {
            item_id: Some("rs_1".into()),
            ..urp::ReasoningMetadata::default()
        },
        id: Some("r_1".into()),
        content: None,
        encrypted: None,
        summary: None,
        source: None,
        extra_body: HashMap::from([
            ("metadata".into(), json!({"wire": "kept"})),
            ("content".into(), json!("deleted_content_never_replayed")),
            ("vendor_flag".into(), json!(true)),
        ]),
    };
    let tool_result = urp::Node::ToolResult {
        signature: None,
        namespace: None,
        name: None,
        id: None,
        tool_type: urp::ToolCallType::Function,
        call_id: "call_1".into(),
        is_error: false,
        cache_breakpoint: None,
        content: vec![urp::ToolResultContent::Text {
            text: "ok".into(),
            cache_breakpoint: None,
            extra_body: HashMap::from([
                ("type".into(), json!("input_text")),
                ("text".into(), json!("wire_text")),
            ]),
        }],
        extra_body: HashMap::from([("name".into(), json!("deleted_name"))]),
    };
    let history = context(vec![reasoning.clone(), tool_result.clone()]).await;
    history
        .retain_response(&response(vec![urp::Node::assistant_text("ok")]))
        .await;
    let cache = history.cache.lock().await;
    let loaded = cache.entries[&history.id].nodes.load().await.unwrap();
    assert_eq!(loaded[0], reasoning);
    assert_eq!(loaded[1], tool_result);
    assert_eq!(loaded[2], urp::Node::assistant_text("ok"));

    // Spool markers must never pass safe_nodes into cross-request history.
    let marker = format!("~monoize-spool:{}~", "a".repeat(64));
    reasoning
        .extra_body_mut()
        .insert("payload".into(), json!(marker));
    let spooled_bytes = urp::encode_lossless_nodes(&[&reasoning]).unwrap();
    assert!(!safe_nodes(&spooled_bytes));
}
