//! Client wire representations are normalized into typed request history and shaped on output.

mod client_inbound;
mod markdown_images;
mod strip_encrypted;
mod think_xml_encode;

use crate::glob::case_sensitive_glob_match;
use crate::urp::{
    DownstreamProtocol, ImageSource, Node, NodeDelta, NodeHeader, OrdinaryRole, TerminalNode,
    UrpResponse, UrpStreamEvent,
};
pub(crate) use client_inbound::normalize_request_for_client_wire;
use markdown_images::take_images_as_markdown;
use std::borrow::Cow;
use std::collections::HashMap;
use strip_encrypted::{strip_encrypted_in_node, strip_encrypted_in_stream_event};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownstreamChatReasoningWire {
    Standard,
    ReasoningContent,
    SummaryOnly,
    ThinkXml,
}

impl DownstreamChatReasoningWire {
    pub(crate) fn reasoning_content<'a>(
        self,
        content: Option<&'a str>,
        summary: Option<&'a str>,
        surface: Option<&str>,
    ) -> Option<&'a str> {
        // A native reasoning_content surface already carries its own alias.
        let content = content.filter(|text| !text.is_empty());
        if surface == Some(crate::urp::CHAT_REASONING_SURFACE_REASONING_CONTENT)
            && content.is_some()
        {
            return None;
        }
        let summary = summary.filter(|text| !text.is_empty());
        match self {
            Self::ReasoningContent => content.or(summary),
            Self::SummaryOnly if summary.is_some() => content.or(summary),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DownstreamWireOptions {
    #[serde(flatten)]
    pub options: DownstreamWireFlatOptions,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_overrides: Vec<ScopedDownstreamWireOverride>,
}

impl std::ops::Deref for DownstreamWireOptions {
    type Target = DownstreamWireFlatOptions;

    fn deref(&self) -> &Self::Target {
        &self.options
    }
}

impl std::ops::DerefMut for DownstreamWireOptions {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.options
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScopedDownstreamWireOverride {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub models: Vec<String>,
    #[serde(flatten)]
    pub options: DownstreamWireFlatOptions,
}

fn default_enabled() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DownstreamWireFlatOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sse_max_frame_length: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strip_encrypted_reasoning: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_reasoning_wire: Option<DownstreamChatReasoningWire>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_think_xml_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub responses_content_to_summary: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assistant_images_to_markdown: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extract_markdown_images: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assistant_image_markdown_template: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDownstreamWire {
    pub sse_max_frame_length: Option<usize>,
    pub strip_encrypted_reasoning: bool,
    pub chat_reasoning_wire: DownstreamChatReasoningWire,
    pub chat_think_xml_tag: Cow<'static, str>,
    pub responses_content_to_summary: bool,
    pub assistant_images_to_markdown: bool,
    pub extract_markdown_images: bool,
    pub assistant_image_markdown_template: Option<String>,
}

impl Default for ResolvedDownstreamWire {
    fn default() -> Self {
        Self {
            sse_max_frame_length: None,
            strip_encrypted_reasoning: false,
            chat_reasoning_wire: DownstreamChatReasoningWire::Standard,
            chat_think_xml_tag: Cow::Borrowed("think"),
            responses_content_to_summary: false,
            assistant_images_to_markdown: false,
            extract_markdown_images: false,
            assistant_image_markdown_template: None,
        }
    }
}

impl DownstreamWireOptions {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub fn merge_flat(&mut self, options: DownstreamWireFlatOptions) {
        self.sse_max_frame_length = options.sse_max_frame_length.or(self.sse_max_frame_length);
        self.strip_encrypted_reasoning = options
            .strip_encrypted_reasoning
            .or(self.strip_encrypted_reasoning);
        self.chat_reasoning_wire = options.chat_reasoning_wire.or(self.chat_reasoning_wire);
        self.chat_think_xml_tag = options
            .chat_think_xml_tag
            .or(self.chat_think_xml_tag.take());
        self.responses_content_to_summary = options
            .responses_content_to_summary
            .or(self.responses_content_to_summary);
        self.assistant_images_to_markdown = options
            .assistant_images_to_markdown
            .or(self.assistant_images_to_markdown);
        self.extract_markdown_images = options
            .extract_markdown_images
            .or(self.extract_markdown_images);
        self.assistant_image_markdown_template = options
            .assistant_image_markdown_template
            .or(self.assistant_image_markdown_template.take());
    }

    pub fn resolve_layers(
        layers: &[&DownstreamWireOptions],
        model: &str,
    ) -> ResolvedDownstreamWire {
        let mut resolved = ResolvedDownstreamWire::default();
        let mut template = None;
        // Root and scoped JSON have the same fields; the latter cannot nest overrides.
        macro_rules! overlay {
            ($options:expr) => {
                if let Some(limit) = $options.sse_max_frame_length.filter(|&limit| limit > 0) {
                    resolved.sse_max_frame_length = Some(limit);
                }
                if let Some(strip) = $options.strip_encrypted_reasoning {
                    resolved.strip_encrypted_reasoning = strip;
                }
                if let Some(wire) = $options.chat_reasoning_wire {
                    resolved.chat_reasoning_wire = wire;
                }
                if let Some(tag) = $options
                    .chat_think_xml_tag
                    .as_deref()
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                {
                    resolved.chat_think_xml_tag = Cow::Owned(tag.to_owned());
                }
                if let Some(convert) = $options.responses_content_to_summary {
                    resolved.responses_content_to_summary = convert;
                }
                if let Some(convert) = $options.assistant_images_to_markdown {
                    resolved.assistant_images_to_markdown = convert;
                }
                if let Some(extract) = $options.extract_markdown_images {
                    resolved.extract_markdown_images = extract;
                }
                if let Some(value) = $options
                    .assistant_image_markdown_template
                    .as_ref()
                    .filter(|s| !s.is_empty())
                {
                    template = Some(value);
                }
            };
        }
        for layer in layers {
            overlay!(layer);
            for entry in &layer.model_overrides {
                if entry.enabled
                    && entry
                        .models
                        .iter()
                        .any(|p| case_sensitive_glob_match(p, model))
                {
                    overlay!(entry.options);
                }
            }
        }
        resolved.assistant_image_markdown_template = template.cloned();
        resolved
    }
}

pub fn resolve_client_wire_for_request(
    global: &DownstreamWireOptions,
    auth: &DownstreamWireOptions,
    model: &str,
) -> ResolvedDownstreamWire {
    DownstreamWireOptions::resolve_layers(&[global, auth], model)
}

pub(crate) fn shape_response_for_downstream_wire(
    resp: &mut UrpResponse,
    protocol: DownstreamProtocol,
    wire: &ResolvedDownstreamWire,
) {
    if wire.strip_encrypted_reasoning {
        resp.output.iter_mut().for_each(strip_encrypted_in_node);
    }
    if protocol == DownstreamProtocol::Responses && wire.responses_content_to_summary {
        resp.output.iter_mut().for_each(content_to_summary);
    }
    if protocol == DownstreamProtocol::ChatCompletions
        && wire.chat_reasoning_wire == DownstreamChatReasoningWire::ThinkXml
    {
        for node in &mut resp.output {
            think_xml_encode::convert_node(node, &wire.chat_think_xml_tag);
        }
    }
    if wire.assistant_images_to_markdown {
        let markdown = take_images_as_markdown(
            &mut resp.output,
            |node| node,
            wire.assistant_image_markdown_template.as_deref(),
        );
        if !markdown.is_empty() {
            let text = resp.output.iter_mut().rev().find_map(|node| match node {
                Node::Text {
                    role: OrdinaryRole::Assistant,
                    content,
                    ..
                } => Some(content),
                _ => None,
            });
            if let Some(text) = text {
                text.push_str(&markdown);
            } else {
                resp.output.push(Node::assistant_text(markdown));
            }
        }
    }
}

pub(crate) struct DownstreamStreamWireShaper {
    strip_encrypted: bool,
    content_to_summary: bool,
    think_xml: Option<Box<think_xml_encode::EncodeState>>,
    images_to_markdown: bool,
    markdown_template: Option<String>,
    held_assistant_images: HashMap<u32, UrpStreamEvent>,
}

impl DownstreamStreamWireShaper {
    pub(crate) fn new(protocol: DownstreamProtocol, wire: &ResolvedDownstreamWire) -> Self {
        let think_xml = protocol == DownstreamProtocol::ChatCompletions
            && wire.chat_reasoning_wire == DownstreamChatReasoningWire::ThinkXml;
        let images_to_markdown = wire.assistant_images_to_markdown;
        Self {
            strip_encrypted: wire.strip_encrypted_reasoning,
            content_to_summary: protocol == DownstreamProtocol::Responses
                && wire.responses_content_to_summary,
            think_xml: think_xml
                .then(|| Box::new(think_xml_encode::EncodeState::new(&wire.chat_think_xml_tag))),
            images_to_markdown,
            markdown_template: wire
                .assistant_image_markdown_template
                .as_ref()
                .filter(|_| images_to_markdown)
                .cloned(),
            held_assistant_images: HashMap::new(),
        }
    }

    pub(crate) fn has_work(&self) -> bool {
        self.strip_encrypted
            || self.content_to_summary
            || self.think_xml.is_some()
            || self.images_to_markdown
    }

    pub(crate) fn shape_event(&mut self, event: UrpStreamEvent) -> Vec<UrpStreamEvent> {
        if self.images_to_markdown {
            match &event {
                UrpStreamEvent::NodeStart {
                    node_index,
                    header:
                        NodeHeader::Image {
                            role: OrdinaryRole::Assistant,
                            ..
                        },
                    ..
                } => {
                    self.held_assistant_images.insert(*node_index, event);
                    return Vec::new();
                }
                UrpStreamEvent::NodeDelta {
                    node_index,
                    delta: NodeDelta::Image { .. },
                    ..
                } if self.held_assistant_images.contains_key(node_index) => {
                    return Vec::new();
                }
                UrpStreamEvent::NodeDone {
                    node_index,
                    node:
                        Node::Image {
                            role: OrdinaryRole::Assistant,
                            source,
                            ..
                        },
                    ..
                } => {
                    let start = self.held_assistant_images.remove(node_index);
                    if !matches!(source, ImageSource::FileId { .. }) {
                        return Vec::new();
                    }
                    let mut out = Vec::new();
                    if let Some(start) = start {
                        out.extend(self.shape_single_event(start));
                    }
                    out.extend(self.shape_single_event(event));
                    return out;
                }
                _ => {}
            }
        }
        self.shape_single_event(event)
    }

    fn shape_single_event(&mut self, mut event: UrpStreamEvent) -> Vec<UrpStreamEvent> {
        if self.strip_encrypted {
            strip_encrypted_in_stream_event(&mut event);
        }
        if self.content_to_summary {
            stream_content_to_summary(&mut event);
        }
        let mut events = match &mut self.think_xml {
            Some(state) => state.apply(event),
            None => vec![event],
        };
        // XML closes any open segments before the terminal snapshot; appended text was never announced.
        if self.images_to_markdown
            && let Some(UrpStreamEvent::ResponseDone { output, .. }) = events.last_mut()
        {
            let markdown = take_images_as_markdown(
                output,
                |entry| &mut entry.node,
                self.markdown_template.as_deref(),
            );
            if !markdown.is_empty() {
                output.push(TerminalNode::unannounced(Node::assistant_text(markdown)));
            }
        }
        events
    }
}

fn content_to_summary(node: &mut Node) {
    if let Node::Reasoning {
        content,
        summary,
        metadata,
        ..
    } = node
        && let Some(text) = content.take().filter(|text| !text.is_empty())
    {
        *summary = Some(text);
        metadata.summary_as_thinking = true;
    }
}

fn stream_content_to_summary(event: &mut UrpStreamEvent) {
    match event {
        UrpStreamEvent::NodeDelta {
            delta:
                NodeDelta::Reasoning {
                    content,
                    summary,
                    metadata,
                    ..
                },
            ..
        } => {
            if let Some(text) = content.take().filter(|text| !text.is_empty()) {
                *summary = Some(text);
                metadata.summary_as_thinking = true;
            }
        }
        UrpStreamEvent::NodeDone { node, .. } => content_to_summary(node),
        UrpStreamEvent::ResponseDone { output, .. } => {
            for entry in output {
                content_to_summary(&mut entry.node);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scoped_fields_overlay_in_order_including_explicit_false_and_standard() {
        let global: DownstreamWireOptions = serde_json::from_value(json!({
            "extract_markdown_images": true,
            "sse_max_frame_length": 128,
            "strip_encrypted_reasoning": true,
            "chat_reasoning_wire": "think_xml",
            "model_overrides":[
                {"models":["o*"], "chat_think_xml_tag":"analysis", "sse_max_frame_length":256},
                {"models":["o3"],"sse_max_frame_length":512},
                {"models":["o3"],"enabled":false,"chat_think_xml_tag":"disabled"}
            ]
        }))
        .unwrap();
        let key: DownstreamWireOptions = serde_json::from_value(json!({
            "strip_encrypted_reasoning":false,
            "model_overrides":[{
                "models":["o3"], "chat_reasoning_wire":"standard", "extract_markdown_images":false
            }]
        }))
        .unwrap();
        let wire = resolve_client_wire_for_request(&global, &key, "o3");
        assert!(!wire.extract_markdown_images);
        assert_eq!(wire.sse_max_frame_length, Some(512));
        assert!(!wire.strip_encrypted_reasoning);
        assert_eq!(wire.chat_think_xml_tag, "analysis");
        assert_eq!(
            wire.chat_reasoning_wire,
            DownstreamChatReasoningWire::Standard
        );
        let other = resolve_client_wire_for_request(&global, &key, "O3");
        assert!(other.extract_markdown_images);
        assert_eq!(other.sse_max_frame_length, Some(128));
        assert_eq!(
            other.chat_reasoning_wire,
            DownstreamChatReasoningWire::ThinkXml
        );
    }

    #[test]
    fn responses_summary_and_encrypted_stripping_cover_delta_and_terminal_extras() {
        let wire = ResolvedDownstreamWire {
            responses_content_to_summary: true,
            strip_encrypted_reasoning: true,
            ..Default::default()
        };
        let mut shaper = DownstreamStreamWireShaper::new(DownstreamProtocol::Responses, &wire);
        let delta = UrpStreamEvent::NodeDelta {
            node_index: 0,
            delta: NodeDelta::Reasoning {
                content: Some("text".into()),
                summary: None,
                metadata: Default::default(),
                encrypted: Some(json!("signature")),
                source: None,
            },
            usage: None,
            extra_body: Default::default(),
        };
        assert!(
            matches!(shaper.shape_event(delta).as_slice(), [UrpStreamEvent::NodeDelta {
            delta:NodeDelta::Reasoning {content:None,summary:Some(text),encrypted:None,metadata,..}, ..
        }] if text=="text" && metadata.summary_as_thinking)
        );
        let mut resp: UrpResponse = serde_json::from_value(json!({
            "id":"r", "model":"m", "output":[
                {"type":"reasoning", "content":"text", "encrypted":"signature", "encrypted_content":"extra"},
            ]
        })).unwrap();
        resp.output.push(Node::NextDownstreamEnvelopeExtra {
            extra_body: std::collections::HashMap::from([
                ("encrypted_content".into(), json!("control")),
                ("other".into(), json!(true)),
            ]),
        });
        let terminal = UrpStreamEvent::ResponseDone {
            usage: None,
            outcome: None,
            finish_reason: None,
            extra_body: Default::default(),
            output: resp
                .output
                .iter()
                .cloned()
                .map(TerminalNode::unannounced)
                .collect(),
        };
        shape_response_for_downstream_wire(&mut resp, DownstreamProtocol::Responses, &wire);
        let Node::Reasoning {
            content: None,
            summary: Some(text),
            metadata,
            encrypted: None,
            extra_body,
            ..
        } = &resp.output[0]
        else {
            panic!()
        };
        assert_eq!(text, "text");
        assert!(metadata.summary_as_thinking);
        assert!(!extra_body.contains_key("encrypted_content"));
        assert_eq!(
            resp.output[1].extra_body(),
            &std::collections::HashMap::from([("other".into(), json!(true))])
        );
        let UrpStreamEvent::ResponseDone { output, .. } =
            shaper.shape_event(terminal).pop().unwrap()
        else {
            panic!()
        };
        assert_eq!(TerminalNode::into_nodes(output), resp.output);
    }
}
