//! Chat stream lifecycle at node and terminal boundaries (STR-15, PC7g, DC7b).

use crate::urp::stream_encode::{self, StreamEncodeOptions};
use crate::urp::wire_options::{
    DownstreamChatReasoningWire, ResolvedDownstreamWire, shape_response_for_downstream_wire,
};
use crate::urp::{
    DownstreamProtocol, Node, NodeDelta, NodeHeader, TerminalNode, UrpResponse, UrpStreamEvent,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use tokio::sync::mpsc;

fn node(value: Value) -> Node {
    serde_json::from_value(value).unwrap()
}

fn start(node_index: u32, node: &Node) -> UrpStreamEvent {
    UrpStreamEvent::NodeStart {
        node_index,
        header: NodeHeader::from(node),
        extra_body: HashMap::new(),
    }
}

fn delta(node_index: u32, delta: NodeDelta) -> UrpStreamEvent {
    UrpStreamEvent::NodeDelta {
        node_index,
        delta,
        usage: None,
        extra_body: HashMap::new(),
    }
}

fn done(node_index: u32, node: &Node) -> UrpStreamEvent {
    UrpStreamEvent::NodeDone {
        node_index,
        node: node.clone(),
        usage: None,
        extra_body: HashMap::new(),
    }
}

fn response_start() -> UrpStreamEvent {
    UrpStreamEvent::ResponseStart {
        usage: None,
        id: "chatcmpl-1".into(),
        model: "upstream".into(),
        created_at: Some(7),
        extra_body: HashMap::new(),
    }
}

async fn encode_live(events: Vec<UrpStreamEvent>, wire: ResolvedDownstreamWire) -> Vec<String> {
    let (tx, mut rx) = mpsc::channel(256);
    let mut options = StreamEncodeOptions::for_test("m");
    options.wire = wire;
    let mut driver =
        stream_encode::StreamEncoderDriver::new(DownstreamProtocol::ChatCompletions, tx, options);
    for event in events {
        driver.feed(event).await.unwrap();
    }
    driver.end().await.unwrap();
    let mut frames = Vec::new();
    while let Some(event) = rx.recv().await {
        frames.push(Ok::<_, Infallible>(event));
    }
    let body = crate::payload::sse::response(futures_util::stream::iter(frames), b"").into_body();
    let wire = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    String::from_utf8(wire.to_vec())
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(str::to_string)
        .collect()
}

#[tokio::test]
async fn node_done_emits_unsent_fragments_and_terminal_entries_resolve_by_index() {
    let reasoning = node(json!({"type":"reasoning","summary":"plan","encrypted":"sealed"}));
    let text = node(json!({"type":"text","role":"assistant","content":"Hello"}));
    let call =
        node(json!({"type":"tool_call","call_id":"call_1","name":"f","arguments":"{\"a\":1}"}));
    let frames = encode_live(
        vec![
            response_start(),
            start(0, &reasoning),
            delta(
                0,
                NodeDelta::Reasoning {
                    metadata: Default::default(),
                    content: None,
                    encrypted: None,
                    summary: Some("plan".into()),
                    source: None,
                },
            ),
            done(0, &reasoning),
            start(1, &text),
            delta(
                1,
                NodeDelta::Text {
                    logprobs: None,
                    citations: Vec::new(),
                    signature: None,
                    content: "Hel".into(),
                },
            ),
            done(1, &text),
            start(2, &call),
            delta(
                2,
                NodeDelta::ToolCallArguments {
                    arguments: "{\"a\"".into(),
                },
            ),
            done(2, &call),
            UrpStreamEvent::ResponseDone {
                outcome: None,
                finish_reason: None,
                usage: None,
                output: vec![
                    TerminalNode::streamed(0, reasoning),
                    TerminalNode::streamed(1, text),
                    TerminalNode::streamed(2, call.clone()),
                    // Neither a claimed index nor an equal `call_id` marks an entry as streamed.
                    TerminalNode::streamed(2, call.clone()),
                    TerminalNode::unannounced(call),
                ],
                extra_body: HashMap::new(),
            },
        ],
        ResolvedDownstreamWire::default(),
    )
    .await;

    assert_eq!(frames.last().map(String::as_str), Some("[DONE]"));
    let chunks: Vec<Value> = frames[..frames.len() - 1]
        .iter()
        .map(|frame| serde_json::from_str(frame).unwrap())
        .collect();
    let mut content = String::new();
    let mut details = Vec::new();
    let mut calls: BTreeMap<u64, (String, String)> = BTreeMap::new();
    let mut finish_reasons = Vec::new();
    for chunk in &chunks {
        assert_eq!(chunk["id"], "chatcmpl-1");
        assert_eq!(chunk["created"], 7);
        let choice = &chunk["choices"][0];
        if let Some(reason) = choice["finish_reason"].as_str() {
            finish_reasons.push(reason.to_string());
        }
        let delta = &choice["delta"];
        content.push_str(delta["content"].as_str().unwrap_or_default());
        for detail in delta["reasoning_details"].as_array().into_iter().flatten() {
            details.push((detail["type"].clone(), detail["data"].clone()));
        }
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            let entry = calls.entry(call["index"].as_u64().unwrap()).or_default();
            if let Some(id) = call["id"].as_str() {
                entry.0 = id.to_string();
            }
            entry
                .1
                .push_str(call["function"]["arguments"].as_str().unwrap_or_default());
        }
    }
    // STR-15: the text suffix and the never-streamed encrypted payload go out at `NodeDone`.
    assert_eq!(content, "Hello");
    assert!(details.contains(&(json!("reasoning.encrypted"), json!("sealed"))));
    assert_eq!(
        calls.into_iter().collect::<Vec<_>>(),
        (0..3u64)
            .map(|index| (index, ("call_1".to_string(), "{\"a\":1}".to_string())))
            .collect::<Vec<_>>()
    );
    assert_eq!(finish_reasons, ["tool_calls"]);
}

fn fragments(frames: &[String], key: &str) -> String {
    frames
        .iter()
        .filter(|frame| frame.as_str() != "[DONE]")
        .map(|frame| serde_json::from_str::<Value>(frame).unwrap())
        .filter_map(|chunk| {
            chunk["choices"][0]["delta"][key]
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

fn reasoning_delta(index: u32, plain: &str) -> UrpStreamEvent {
    delta(
        index,
        NodeDelta::Reasoning {
            content: Some(plain.into()),
            metadata: Default::default(),
            summary: None,
            encrypted: None,
            source: None,
        },
    )
}

#[tokio::test]
async fn chat_aliases_match_on_deltas_unsent_suffixes_and_terminal_only_summaries() {
    use DownstreamChatReasoningWire::*;
    for (mode, expected) in [
        (Standard, ""),
        (ReasoningContent, "rawsummary"),
        (SummaryOnly, "summary"),
    ] {
        let resp: UrpResponse = serde_json::from_value(json!({
            "id":"chatcmpl-1", "model":"upstream", "created_at":7,
            "output":[{"type":"reasoning","content":"raw"}, {"type":"reasoning","summary":"summary"}]
        })).unwrap();
        let nonstream =
            crate::urp::encode::openai_chat::encode_response_with_wire(&resp, "m", mode).unwrap();
        let message = &nonstream["choices"][0]["message"];
        assert_eq!(message["reasoning"], "rawsummary");
        assert_eq!(
            message.get("reasoning_content").and_then(Value::as_str),
            (!expected.is_empty()).then_some(expected)
        );
        let frames = encode_live(
            vec![
                response_start(),
                start(0, &resp.output[0]),
                reasoning_delta(0, "r"),
                done(0, &resp.output[0]),
                UrpStreamEvent::ResponseDone {
                    finish_reason: None,
                    usage: None,
                    outcome: None,
                    extra_body: HashMap::new(),
                    output: vec![
                        TerminalNode::streamed(0, resp.output[0].clone()),
                        TerminalNode::unannounced(resp.output[1].clone()),
                    ],
                },
            ],
            ResolvedDownstreamWire {
                chat_reasoning_wire: mode,
                ..Default::default()
            },
        )
        .await;
        assert_eq!(fragments(&frames, "reasoning_content"), expected);
        assert_eq!(fragments(&frames, "reasoning"), "rawsummary");
    }
}

#[tokio::test]
async fn interrupted_xml_resumes_after_text_without_duplicating_terminal_output() {
    let thought = node(json!({"type":"reasoning", "content":"AB", "encrypted":"sealed"}));
    let text = Node::assistant_text("answer");
    let wire = ResolvedDownstreamWire {
        chat_reasoning_wire: DownstreamChatReasoningWire::ThinkXml,
        chat_think_xml_tag: "plan".into(),
        strip_encrypted_reasoning: true,
        ..Default::default()
    };
    let frames = encode_live(
        vec![
            response_start(),
            start(4, &thought),
            reasoning_delta(4, "A"),
            start(9, &text),
            reasoning_delta(4, "B"),
            done(9, &text),
            done(4, &thought),
            UrpStreamEvent::ResponseDone {
                finish_reason: None,
                usage: None,
                outcome: None,
                extra_body: HashMap::new(),
                output: vec![
                    TerminalNode::streamed(4, thought),
                    TerminalNode::streamed(9, text),
                ],
            },
        ],
        wire,
    )
    .await;
    assert_eq!(
        fragments(&frames, "content"),
        "<plan>A</plan>answer<plan>B</plan>"
    );
    assert!(
        frames
            .iter()
            .all(|frame| !frame.contains("reasoning") && !frame.contains("sealed"))
    );
}

#[test]
fn think_xml_keeps_opaque_only_nodes_and_uses_summary_when_content_is_empty() {
    let mut resp: UrpResponse = serde_json::from_value(json!({
        "id":"chatcmpl-1", "model":"upstream", "created_at":7,
        "output":[{"type":"reasoning","content":"", "summary":"A"},{"type":"reasoning","encrypted":"opaque"}]
    })).unwrap();
    let wire = ResolvedDownstreamWire {
        chat_reasoning_wire: DownstreamChatReasoningWire::ThinkXml,
        ..Default::default()
    };
    shape_response_for_downstream_wire(&mut resp, DownstreamProtocol::ChatCompletions, &wire);
    assert_eq!(resp.output[0], Node::assistant_text("<think>A</think>"));
    assert_eq!(
        resp.output[1],
        node(json!({"type":"reasoning","encrypted":"opaque"}))
    );
}
