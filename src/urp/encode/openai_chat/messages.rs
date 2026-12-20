//! PC2: URP input nodes to the Chat `messages[]` array of an upstream request.

use super::reasoning::{ReasoningTarget, insert_mapped_reasoning, insert_reasoning_fields};
use super::{
    ChatDialect, chat_provider_item_wire_body, encode_chat_provider_part, encode_chat_tool_call,
    encode_legacy_function_call, flag_set, is_legacy_function_call, merge_chat_wire_extra,
};
use crate::urp::capabilities::{ChatWirePath, ResolvedModelCapabilities, is_chat_opaque};
use crate::urp::encode::{data_url_from_base64, ordinary_role_to_str, take_or_clone};
use crate::urp::grouping::{EnvelopeMut, envelopes_mut};
use crate::urp::{
    AudioSource, CHAT_CONTENT_SHAPE_EXTRA_KEY, CHAT_LEGACY_FUNCTION_RESULT_EXTRA_KEY,
    CHAT_MESSAGE_AUDIO_EXTRA_KEY, CHAT_MESSAGE_ITEM_EXTRA_KEY, CHAT_OMITTED_CONTENT_EXTRA_KEY,
    CLIENT_MARKDOWN_IMAGE_EXTRA_KEY, FileSource, ImageSource, MediaMetadata, Node, OrdinaryRole,
    ProviderProtocol, ToolResultContent, is_internal_key,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::fmt::Write;

pub(super) fn prepare_assistant_images(nodes: &mut Vec<Node>, extract_all: bool) {
    let mut previous_image = nodes
        .first_mut()
        .is_some_and(|node| render_assistant_image(node, extract_all));
    // Collapse only the text boundaries introduced by image conversion.
    nodes.dedup_by(|next, previous| {
        let was_image = std::mem::replace(
            &mut previous_image,
            render_assistant_image(next, extract_all),
        );
        if !was_image && !previous_image {
            return false;
        }
        let (Some(left), Some(right)) =
            (plain_assistant_text(previous), plain_assistant_text(next))
        else {
            return false;
        };
        left.push_str(right);
        true
    });
}

fn plain_assistant_text(node: &mut Node) -> Option<&mut String> {
    match node {
        Node::Text {
            role: OrdinaryRole::Assistant,
            content,
            phase: None,
            cache_breakpoint: None,
            citations,
            extra_body,
            ..
        } if citations.is_empty() && extra_body.is_empty() => Some(content),
        _ => None,
    }
}

fn render_assistant_image(node: &mut Node, extract_all: bool) -> bool {
    let Node::Image {
        role: OrdinaryRole::Assistant,
        source,
        metadata,
        id,
        extra_body,
    } = node
    else {
        return false;
    };
    if !extract_all && !extra_body.contains_key(CLIENT_MARKDOWN_IMAGE_EXTRA_KEY) {
        return false;
    }
    let content = match source {
        ImageSource::Base64 { media_type, data } => {
            format!("![image](data:{media_type};base64,{data})")
        }
        ImageSource::Url { url, .. } => format!("![image]({url})"),
        ImageSource::FileId { .. } => return false,
    };
    extra_body.remove(CLIENT_MARKDOWN_IMAGE_EXTRA_KEY);
    extra_body.retain(|key, _| is_internal_key(key));
    *node = Node::Text {
        role: OrdinaryRole::Assistant,
        content,
        id: id.take(),
        phase: None,
        logprobs: None,
        signature: None,
        citations: Vec::new(),
        cache_breakpoint: metadata.cache_breakpoint.take(),
        extra_body: std::mem::take(extra_body),
    };
    true
}

pub(super) fn encode_messages(
    nodes: &mut [Node],
    dialect: ChatDialect,
    caps: &ResolvedModelCapabilities,
    consume: bool,
) -> Vec<Value> {
    let mut out = Vec::new();
    let paths = caps.chat_wire_paths();
    for envelope in envelopes_mut(nodes) {
        let (role, nodes, extra) = match envelope {
            EnvelopeMut::Message {
                role, nodes, extra, ..
            } => (role, nodes, extra),
            EnvelopeMut::ToolResult { node, extra } => {
                if let Some(message) = encode_tool_result_message(node, &extra, dialect, consume) {
                    out.push(message);
                }
                continue;
            }
        };
        let assistant = role == OrdinaryRole::Assistant;
        let reasoning = ReasoningTarget::Request {
            dialect,
            reasoning_details: caps.chat_reasoning_details,
            wire_paths: paths.as_ref().filter(|_| assistant),
        };
        let tag = caps
            .chat_think_xml_tag
            .as_deref()
            .filter(|_| assistant && caps.chat_think_xml_encode);
        let signature_path = reasoning
            .wire_paths()
            .and_then(|paths| paths.tool_signature.as_ref());
        let mut pending: Option<PendingChatMessage<'_>> = None;
        for node in nodes {
            // A Chat-native message item splits the envelope and replays verbatim.
            if let Node::ProviderItem {
                origin_protocol: ProviderProtocol::ChatCompletion,
                id,
                item_type,
                body,
                extra_body,
                ..
            } = node
                && flag_set(extra_body, CHAT_MESSAGE_ITEM_EXTRA_KEY)
            {
                if let Some(message) = pending.take() {
                    message.flush(reasoning, tag, &mut out);
                }
                out.push(chat_provider_item_wire_body(
                    id.as_deref(),
                    item_type,
                    body,
                    extra_body,
                ));
                continue;
            }
            pending
                .get_or_insert_with(|| PendingChatMessage::new(role, extra.clone()))
                .push(node, dialect, signature_path, consume);
        }
        if let Some(message) = pending {
            message.flush(reasoning, tag, &mut out);
        }
    }
    out
}

struct PendingChatMessage<'a> {
    role: OrdinaryRole,
    content_parts: Vec<Value>,
    content_shape: Option<Value>,
    omitted_content: Option<bool>,
    tool_calls: Vec<Value>,
    refusal: Option<String>,
    reasoning: Vec<&'a Node>,
    legacy_function_call: Option<Value>,
    message_extra: HashMap<String, Value>,
}

impl<'a> PendingChatMessage<'a> {
    fn new(role: OrdinaryRole, message_extra: HashMap<String, Value>) -> Self {
        Self {
            role,
            content_parts: Vec::new(),
            content_shape: None,
            omitted_content: None,
            tool_calls: Vec::new(),
            refusal: None,
            reasoning: Vec::new(),
            legacy_function_call: None,
            message_extra,
        }
    }

    fn push(
        &mut self,
        node: &'a mut Node,
        dialect: ChatDialect,
        signature_path: Option<&ChatWirePath>,
        consume: bool,
    ) {
        if let Some(omitted) = node.extra_body().get(CHAT_OMITTED_CONTENT_EXTRA_KEY) {
            self.omitted_content = omitted.as_bool();
        }
        if let Some(shape) = node.extra_body().get(CHAT_CONTENT_SHAPE_EXTRA_KEY) {
            self.content_shape = Some(shape.clone());
        }
        match node {
            Node::Audio {
                metadata,
                extra_body,
                ..
            } if metadata.generated_audio || flag_set(extra_body, CHAT_MESSAGE_AUDIO_EXTRA_KEY) => {
                if let Some(id) = &metadata.reference_id {
                    self.message_extra
                        .insert("audio".into(), json!({ "id": id }));
                }
            }
            Node::ProviderItem {
                id,
                item_type,
                origin_protocol: ProviderProtocol::ChatCompletion,
                body,
                extra_body,
                ..
            } if flag_set(extra_body, CHAT_MESSAGE_AUDIO_EXTRA_KEY) => {
                self.message_extra.insert(
                    "audio".to_string(),
                    chat_provider_item_wire_body(id.as_deref(), item_type, body, extra_body),
                );
            }
            Node::Text {
                content,
                citations,
                phase,
                extra_body,
                ..
            } => {
                self.push_annotations(citations);
                let text = take_or_clone(content, consume);
                self.content_parts
                    .push(encode_text_part(text, phase.as_deref(), extra_body));
            }
            Node::Image {
                metadata,
                source,
                extra_body,
                ..
            } => self.push_content(encode_image_part_in_place(
                metadata, source, extra_body, consume,
            )),
            Node::File {
                metadata,
                source,
                extra_body,
                ..
            } => self.push_content(encode_file_part(
                metadata, source, extra_body, dialect, consume,
            )),
            Node::Audio {
                source, extra_body, ..
            } => self.push_content(encode_audio_part(source, extra_body, consume)),
            Node::ProviderItem {
                id,
                item_type,
                origin_protocol,
                body,
                extra_body,
                ..
            } => self.push_content(encode_chat_provider_part(
                *origin_protocol,
                id.as_deref(),
                item_type,
                body,
                extra_body,
            )),
            Node::Refusal { content, .. } => self.refusal = Some(take_or_clone(content, consume)),
            Node::Reasoning { .. } => self.reasoning.push(node),
            Node::ToolCall {
                tool_type,
                call_id,
                name,
                arguments,
                signature,
                extra_body,
                ..
            } => {
                let signature = signature.as_ref().filter(|value| is_chat_opaque(value));
                if is_legacy_function_call(*tool_type, extra_body)
                    && signature_path.zip(signature).is_none()
                {
                    self.legacy_function_call =
                        Some(encode_legacy_function_call(name, arguments, extra_body));
                } else {
                    let mut call = encode_chat_tool_call(*tool_type, call_id, name, arguments);
                    if let Some(path) = signature_path {
                        let obj = call.as_object_mut().expect("encoded tool call object");
                        merge_chat_wire_extra(obj, extra_body);
                        if let Some(signature) = signature {
                            path.write(obj, signature.clone());
                        }
                    }
                    self.tool_calls.push(call);
                }
            }
            Node::ToolResult { .. } | Node::NextDownstreamEnvelopeExtra { .. } => {}
        }
    }

    fn push_annotations(&mut self, citations: &[crate::urp::Citation]) {
        if !citations.is_empty() {
            self.message_extra
                .entry("annotations".into())
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .expect("canonical annotations array")
                .extend(crate::urp::citations::encode(
                    citations,
                    ProviderProtocol::ChatCompletion,
                    0,
                ));
        }
    }

    fn push_content(&mut self, part: Option<Value>) {
        if let Some(part) = part {
            self.content_parts.push(part);
        }
    }

    fn prepend_reasoning_xml(&mut self, tag: &str) {
        let mut prefix = String::new();
        self.reasoning.retain(|node| {
            let Node::Reasoning {
                metadata,
                content,
                summary,
                encrypted: None,
                ..
            } = node
            else {
                return true;
            };
            if metadata.redacted || metadata.downstream_only {
                return true;
            }
            let Some(plain) = content
                .as_deref()
                .filter(|text| !text.is_empty())
                .or_else(|| summary.as_deref().filter(|text| !text.is_empty()))
            else {
                return true;
            };
            write!(prefix, "<{tag}>{plain}</{tag}>").unwrap();
            false
        });
        if prefix.is_empty() {
            return;
        }
        if let Some(first) = self.content_parts.first_mut()
            && first.get("type").and_then(Value::as_str) == Some("text")
            && let Some(Value::String(text)) = first.get_mut("text")
        {
            text.insert_str(0, &prefix);
        } else {
            self.content_parts
                .insert(0, encode_text_part(prefix, None, &HashMap::new()));
        }
    }

    fn flush(mut self, reasoning: ReasoningTarget<'_>, tag: Option<&str>, out: &mut Vec<Value>) {
        if let Some(tag) = tag {
            self.prepend_reasoning_xml(tag);
        }
        let mut reasoning_fields = Map::new();
        insert_reasoning_fields(&mut reasoning_fields, &self.reasoning, reasoning);
        let otherwise_empty = self.content_parts.is_empty()
            && self.tool_calls.is_empty()
            && self.refusal.is_none()
            && reasoning_fields.is_empty()
            && self.legacy_function_call.is_none()
            && self.message_extra.is_empty();
        let paths = reasoning.wire_paths();
        if otherwise_empty && (paths.is_none() || self.reasoning.is_empty()) {
            return;
        }

        let mut m = Map::new();
        m.insert(
            "role".to_string(),
            Value::String(ordinary_role_to_str(self.role).to_string()),
        );
        if self.role != OrdinaryRole::Assistant
            || !self.content_parts.is_empty()
            || self.content_shape.is_some()
        {
            m.insert(
                "content".to_string(),
                message_content(self.content_parts, self.content_shape.as_ref()),
            );
        } else if self.omitted_content != Some(true) {
            // Generated assistant actions and native nulls have no text. Only an explicit
            // empty string on the source message calls for an empty string here.
            let content = match self.omitted_content {
                Some(false) => Value::String(String::new()),
                _ => Value::Null,
            };
            m.insert("content".to_string(), content);
        }
        if let Some(refusal) = self.refusal {
            m.insert("refusal".to_string(), Value::String(refusal));
        }
        if !self.tool_calls.is_empty() {
            m.insert("tool_calls".to_string(), Value::Array(self.tool_calls));
        }
        if let Some(function_call) = self.legacy_function_call {
            m.insert("function_call".to_string(), function_call);
        }
        m.extend(reasoning_fields);
        if let Some(paths) = paths {
            for (key, value) in self.message_extra {
                if !is_internal_key(&key) && !m.contains_key(&key) {
                    let value = if paths.claims(&key) {
                        let Some(value) = paths.clone_message_extra(&key, &value) else {
                            continue;
                        };
                        value
                    } else {
                        value
                    };
                    m.insert(key, value);
                }
            }
            if !insert_mapped_reasoning(&mut m, &self.reasoning, paths) && otherwise_empty {
                return;
            }
        } else {
            merge_chat_wire_extra(&mut m, &self.message_extra);
        }
        out.push(Value::Object(m));
    }
}

/// PC2.2: only a lone plain text part without an explicit array shape can collapse.
fn message_content(mut content_parts: Vec<Value>, shape: Option<&Value>) -> Value {
    if shape.is_some_and(Value::is_array) {
        return Value::Array(content_parts);
    }
    if content_parts.is_empty() && shape.is_some_and(Value::is_null) {
        return Value::Null;
    }
    let collapsible = content_parts.len() == 1
        && content_parts[0].as_object().is_some_and(|part| {
            part.len() == 2
                && part.get("type").and_then(Value::as_str) == Some("text")
                && part.get("text").is_some_and(Value::is_string)
        });
    if collapsible {
        content_parts[0]["text"].take()
    } else if content_parts.is_empty() {
        Value::String(String::new())
    } else {
        Value::Array(content_parts)
    }
}

fn encode_text_part(
    content: String,
    phase: Option<&str>,
    extra_body: &HashMap<String, Value>,
) -> Value {
    let mut block = Map::from_iter([
        ("type".to_string(), json!("text")),
        ("text".to_string(), Value::String(content)),
    ]);
    // The typed `phase` is the only owner of that member; a stale extra copy never reaches the wire.
    if let Some(phase) = phase {
        block.insert("phase".to_string(), json!(phase));
    }
    for (key, value) in extra_body {
        if key != "phase" && !is_internal_key(key) && !block.contains_key(key) {
            block.insert(key.clone(), value.clone());
        }
    }
    Value::Object(block)
}

fn build_image_part(
    url: String,
    detail: Option<&String>,
    metadata: &MediaMetadata,
    extra_body: &HashMap<String, Value>,
) -> Value {
    let mut image_url = Map::from_iter([("url".to_string(), Value::String(url))]);
    if let Some(detail) = detail {
        image_url.insert("detail".into(), json!(detail));
    }
    let mut block = Map::from_iter([
        ("type".to_string(), json!("image_url")),
        ("image_url".to_string(), Value::Object(image_url)),
    ]);
    merge_chat_wire_extra(&mut block, extra_body);
    if let Some(signature) = &metadata.signature {
        let extra = block.entry("extra_content").or_insert_with(|| json!({}));
        if let Some(extra) = extra.as_object_mut() {
            let google = extra.entry("google").or_insert_with(|| json!({}));
            if let Some(google) = google.as_object_mut() {
                google.insert("thought_signature".into(), signature.clone());
            }
        }
    }
    if let Some(thought) = metadata.thought {
        block.insert("thought".into(), json!(thought));
    }
    for key in ["detail", "filename", "media_type", "source"] {
        block.remove(key);
    }
    Value::Object(block)
}

pub(super) fn encode_image_part(
    metadata: &MediaMetadata,
    source: &ImageSource,
    extra_body: &HashMap<String, Value>,
) -> Option<Value> {
    let (url, detail) = match source {
        ImageSource::Url { url, detail } => (url.clone(), detail.as_ref()),
        ImageSource::Base64 { media_type, data } => (
            format!("data:{media_type};base64,{data}"),
            metadata.detail.as_ref(),
        ),
        ImageSource::FileId { .. } => return None,
    };
    Some(build_image_part(url, detail, metadata, extra_body))
}

fn encode_image_part_in_place(
    metadata: &MediaMetadata,
    source: &mut ImageSource,
    extra_body: &HashMap<String, Value>,
    consume: bool,
) -> Option<Value> {
    let (url, detail) = match source {
        ImageSource::Url { url, detail } => (take_or_clone(url, consume), detail.as_ref()),
        ImageSource::Base64 { media_type, data } => (
            data_url_from_base64(media_type, data, consume),
            metadata.detail.as_ref(),
        ),
        ImageSource::FileId { .. } => return None,
    };
    Some(build_image_part(url, detail, metadata, extra_body))
}

fn encode_file_part(
    metadata: &MediaMetadata,
    source: &mut FileSource,
    extra_body: &HashMap<String, Value>,
    dialect: ChatDialect,
    consume: bool,
) -> Option<Value> {
    let mut file = match source {
        FileSource::FileId { file_id }
            if crate::urp::media::resource_matches(metadata, ProviderProtocol::ChatCompletion) =>
        {
            json!({ "file_id": file_id })
        }
        FileSource::Base64 { media_type, data } => {
            json!({ "file_data": data_url_from_base64(media_type, data, consume) })
        }
        FileSource::Url { url } if dialect == ChatDialect::OpenRouter => {
            json!({ "file_data": take_or_clone(url, consume) })
        }
        FileSource::Url { .. }
        | FileSource::FileId { .. }
        | FileSource::Text { .. }
        | FileSource::Content { .. } => return None,
    };
    if let Some(filename) = &metadata.filename {
        file["filename"] = json!(filename);
    }
    let mut block = Map::new();
    merge_chat_wire_extra(&mut block, extra_body);
    for key in [
        "filename",
        "detail",
        "media_type",
        "source",
        "file_url",
        "url",
        "file_id",
        "file_data",
    ] {
        block.remove(key);
    }
    block.insert("type".into(), json!("file"));
    block.insert("file".into(), file);
    Some(Value::Object(block))
}

fn encode_audio_part(
    source: &mut AudioSource,
    extra_body: &HashMap<String, Value>,
    consume: bool,
) -> Option<Value> {
    let AudioSource::Base64 { media_type, data } = source else {
        return None;
    };
    let format = match media_type.as_str() {
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/mpeg" | "audio/mp3" => "mp3",
        _ => return None,
    };
    let mut block = Map::from_iter([
        ("type".to_string(), json!("input_audio")),
        (
            "input_audio".to_string(),
            json!({ "data": take_or_clone(data, consume), "format": format }),
        ),
    ]);
    merge_chat_wire_extra(&mut block, extra_body);
    Some(Value::Object(block))
}

/// A `role = "tool"` message, or `role = "function"` for a deprecated function result (PC2.9).
fn encode_tool_result_message(
    node: &mut Node,
    extra: &HashMap<String, Value>,
    dialect: ChatDialect,
    consume: bool,
) -> Option<Value> {
    let Node::ToolResult {
        id,
        call_id,
        name,
        content,
        is_error,
        extra_body,
        ..
    } = node
    else {
        return None;
    };
    let content = encode_tool_result_content(
        content,
        *is_error,
        dialect,
        consume,
        extra_body.get(CHAT_CONTENT_SHAPE_EXTRA_KEY),
    );
    let mut m = Map::new();
    if extra_body.contains_key(CHAT_LEGACY_FUNCTION_RESULT_EXTRA_KEY)
        || extra.contains_key(CHAT_LEGACY_FUNCTION_RESULT_EXTRA_KEY)
    {
        m.insert("role".to_string(), Value::String("function".to_string()));
        m.insert("content".to_string(), content);
    } else {
        m.insert("role".to_string(), Value::String("tool".to_string()));
        m.insert("content".to_string(), content);
        m.insert("tool_call_id".to_string(), Value::String(call_id.clone()));
    }
    // The node's own extras win over those of preceding control nodes.
    merge_chat_wire_extra(&mut m, extra_body);
    merge_chat_wire_extra(&mut m, extra);
    m.remove("id");
    m.remove("name");
    m.remove("is_error");
    if let Some(id) = id {
        m.insert("id".to_string(), Value::String(id.clone()));
    }
    if let Some(name) = name {
        m.insert("name".to_string(), Value::String(name.clone()));
    }
    Some(Value::Object(m))
}

/// PC2.10: OpenRouter supports media parts; only a lone plain text part can collapse to a string.
fn encode_tool_result_content(
    content: &mut [ToolResultContent],
    is_error: bool,
    dialect: ChatDialect,
    consume: bool,
    shape: Option<&Value>,
) -> Value {
    let mut parts = Vec::with_capacity(content.len());
    let mut needs_prefix = is_error;
    for entry in content {
        let part = match entry {
            ToolResultContent::Text {
                text, extra_body, ..
            } => {
                let text = if std::mem::take(&mut needs_prefix) {
                    format!("Error: {text}")
                } else {
                    take_or_clone(text, consume)
                };
                let mut part = Map::from_iter([
                    ("type".to_owned(), json!("text")),
                    ("text".to_owned(), Value::String(text)),
                ]);
                merge_chat_wire_extra(&mut part, extra_body);
                Some(Value::Object(part))
            }
            ToolResultContent::Image {
                source,
                metadata,
                extra_body,
            } if dialect == ChatDialect::OpenRouter => {
                encode_image_part_in_place(metadata, source, extra_body, consume)
            }
            ToolResultContent::File {
                source,
                metadata,
                extra_body,
            } if dialect == ChatDialect::OpenRouter => {
                encode_file_part(metadata, source, extra_body, dialect, consume)
            }
            _ => None,
        };
        parts.extend(part);
    }
    if needs_prefix {
        parts.insert(0, json!({"type": "text", "text": "Error"}));
    }
    message_content(parts, shape)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::urp::UrpRequest;
    use crate::urp::encode::{EncodeContext, openai_chat::encode_request_with_context};
    use crate::urp::wire_options::{
        DownstreamChatReasoningWire, ResolvedDownstreamWire, normalize_request_for_client_wire,
    };

    #[test]
    fn chat_request_roundtrips_history_before_media_validation_without_duplicate_reasoning() {
        let mut req = UrpRequest::empty_with_model("m".into(), None);
        let history = "<plan>why</plan>first![image](data:image/png;base64,YQ==)last![image](https://example.org/x)";
        req.input.push(Node::assistant_text(history));
        req.input.push(Node::text(
            OrdinaryRole::User,
            "![user](https://example.org/y)",
        ));
        let wire = ResolvedDownstreamWire {
            chat_reasoning_wire: DownstreamChatReasoningWire::ThinkXml,
            chat_think_xml_tag: "plan".into(),
            extract_markdown_images: true,
            ..Default::default()
        };
        normalize_request_for_client_wire(&mut req, &wire);
        let dialect = ChatDialect::DeepSeek;
        let mut caps = crate::urp::capabilities::builtin_protocol_baseline(
            ProviderProtocol::ChatCompletion,
            Some(dialect),
        );
        caps.apply_patch(&serde_json::from_value(json!({
            "chat_think_xml_tag":"plan", "chat_think_xml_encode":true, "extract_markdown_images":true
        })).unwrap());
        let ctx = EncodeContext {
            capabilities: &caps,
            same_family: true,
            budget_tiers: &Default::default(),
            tool_rules: &Default::default(),
        };
        let body = encode_request_with_context(&req, "m", dialect, &ctx).unwrap();
        assert_eq!(
            body["messages"][0],
            json!({"role":"assistant", "content":history})
        );
        assert_eq!(body["messages"][1]["content"][0]["type"], "image_url");
        assert!(matches!(
            req.input[2],
            Node::Image {
                role: OrdinaryRole::Assistant,
                ..
            }
        ));
    }
}
