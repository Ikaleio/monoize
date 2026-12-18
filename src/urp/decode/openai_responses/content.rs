use crate::urp::decode::{
    parse_compatible_media_node, parse_compatible_media_node_mut, split_extra, value_to_text,
};
use crate::urp::{
    AudioSource, FileSource, ImageSource, Node, OrdinaryRole, ProviderProtocol,
    RESPONSES_AUDIO_FORMAT_SHAPE_KEY, RESPONSES_CONTENT_PART_SHAPE_KEY, RESPONSES_INPUT_SHAPE_KEY,
    ToolResultContent,
};
use serde_json::{Map, Value};
use std::collections::HashMap;

pub(super) fn is_audio_reference(obj: &Map<String, Value>) -> bool {
    obj.get("type").and_then(Value::as_str) == Some("input_audio") && obj.contains_key("file_id")
}

fn reference_media_type(format: &Value) -> Option<String> {
    let mime = format.get("type")?.as_str()?;
    let media_type = match (mime, format.get("sample_rate")) {
        ("audio/pcm", Some(rate)) => format!("audio/pcm;rate={}", rate.as_u64()?),
        ("audio/pcm", None) | (_, Some(_)) => return None,
        _ => mime.to_owned(),
    };
    let (canonical, _) = crate::urp::media::responses_audio_format(&media_type)?;
    (canonical == mime).then_some(media_type)
}

pub(super) fn validate_audio_reference(obj: &Map<String, Value>) -> Result<(), String> {
    if obj
        .get("file_id")
        .and_then(Value::as_str)
        .is_none_or(|id| id.trim().is_empty())
        || [
            "audio_url",
            "input_audio",
            "audio",
            "audio_base64",
            "data",
            "source",
            "url",
        ]
        .iter()
        .any(|key| obj.contains_key(*key))
        || obj
            .get("format")
            .is_some_and(|v| reference_media_type(v).is_none())
    {
        return Err("Malformed input_audio file reference.".into());
    }
    Ok(())
}

/// File IDs must stay on the typed resource path for route binding and replay.
/// AudioSource has no file-id variant; the shape selects the Responses carrier.
fn audio_reference_node(obj: &Map<String, Value>, role: OrdinaryRole) -> Option<Node> {
    if !is_audio_reference(obj) {
        return None;
    }
    let file_id = obj.get("file_id")?.as_str()?.to_owned();
    let mut metadata = crate::urp::decode::media::media_metadata(obj, true, false);
    let mut extra_body = split_extra(obj, &["type", "file_id", "format"]);
    extra_body.insert(
        RESPONSES_CONTENT_PART_SHAPE_KEY.into(),
        Value::from("input_audio"),
    );
    if let Some(format) = obj.get("format") {
        metadata.media_type = Some(reference_media_type(format)?);
        let extra = split_extra(format.as_object()?, &["type", "sample_rate"]);
        extra_body.insert(
            RESPONSES_AUDIO_FORMAT_SHAPE_KEY.into(),
            Value::Object(extra.into_iter().collect()),
        );
    }
    Some(Node::File {
        role,
        id: None,
        source: FileSource::FileId { file_id },
        metadata,
        extra_body,
    })
}

/// Item and content-part `type` values that decode as one compatible content part.
pub(super) fn is_content_part_type(kind: &str) -> bool {
    matches!(
        kind,
        "input_text"
            | "output_text"
            | "text"
            | "image"
            | "image_url"
            | "input_image"
            | "output_image"
            | "file"
            | "document"
            | "input_file"
            | "output_file"
            | "audio"
            | "input_audio"
            | "output_audio"
    )
}

/// A message `phase` applies to every text part; without one, a part's own `phase` member does.
fn text_node(
    content: String,
    role: OrdinaryRole,
    message_phase: Option<&str>,
    mut extra_body: HashMap<String, Value>,
) -> Node {
    let part_phase = extra_body.remove("phase");
    let phase = match message_phase {
        Some(phase) => Some(phase.to_string()),
        None => part_phase.and_then(|value| value.as_str().map(str::to_string)),
    };
    let citations = extra_body
        .remove("annotations")
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let logprobs = crate::urp::logprobs::decode(extra_body.remove("logprobs").as_ref());
    // A history part can score just a prefix. Keep its extent, not a second copy
    // of the tokens. Full scores still require an exact match after text edits.
    if let Some(scores) = logprobs.as_ref().filter(|scores| !scores.is_empty()) {
        let bytes: usize = scores
            .iter()
            .map(|entry| {
                let score = &entry.score;
                score.bytes.as_ref().map_or(score.token.len(), Vec::len)
            })
            .sum();
        if bytes < content.len() {
            extra_body.insert(RESPONSES_CONTENT_PART_SHAPE_KEY.into(), Value::from(bytes));
        }
    }
    Node::Text {
        logprobs,
        signature: None,
        citations: crate::urp::citations::decode(citations, ProviderProtocol::Responses),
        id: None,
        role,
        phase,
        content,
        extra_body,
        cache_breakpoint: None,
    }
}

fn retain_image_shape(mut node: Node, obj: &Map<String, Value>) -> Node {
    if let Node::Image {
        source: ImageSource::FileId { .. },
        extra_body,
        ..
    } = &mut node
        && obj.get("image_url") == Some(&Value::Null)
    {
        extra_body.insert(RESPONSES_CONTENT_PART_SHAPE_KEY.into(), Value::Null);
    }
    node
}

/// Decodes one object content part. A part no URP node models becomes a `ProviderItem` marked
/// with its native content-part shape so encoders return it inside a message.
pub(super) fn content_object_node(
    obj: &Map<String, Value>,
    role: OrdinaryRole,
    message_phase: Option<&str>,
) -> Node {
    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("");
    if matches!(kind, "text" | "input_text" | "output_text")
        && let Some(text) = obj
            .get("text")
            .or_else(|| obj.get("content"))
            .and_then(Value::as_str)
    {
        return text_node(
            text.to_string(),
            role,
            message_phase,
            split_extra(obj, &["type", "text", "content"]),
        );
    }
    if kind == "refusal"
        && let Some(text) = obj.get("refusal").and_then(Value::as_str)
    {
        return Node::Refusal {
            logprobs: None,
            id: None,
            content: text.to_string(),
            extra_body: split_extra(obj, &["type", "refusal"]),
        };
    }
    if let Some(node) = audio_reference_node(obj, role) {
        return node;
    }
    if let Ok(Some(node)) = parse_compatible_media_node(obj, role) {
        return retain_image_shape(node, obj);
    }
    Node::ProviderItem {
        id: obj.get("id").and_then(Value::as_str).map(str::to_owned),
        origin_protocol: ProviderProtocol::Responses,
        role,
        item_type: kind.to_string(),
        body: Value::Object(obj.clone()),
        extra_body: HashMap::from([(
            RESPONSES_CONTENT_PART_SHAPE_KEY.to_string(),
            Value::Bool(true),
        )]),
    }
}

pub(super) fn content_object_node_mut(
    obj: &mut Map<String, Value>,
    role: OrdinaryRole,
    message_phase: Option<&str>,
) -> Node {
    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("");
    if matches!(kind, "text" | "input_text" | "output_text") {
        let key = if obj.get("text").and_then(Value::as_str).is_some() {
            Some("text")
        } else if obj.get("content").and_then(Value::as_str).is_some() {
            Some("content")
        } else {
            None
        };
        if let Some(key) = key {
            let extra = split_extra(obj, &["type", "text", "content"]);
            let text = match obj.get_mut(key) {
                Some(Value::String(s)) => std::mem::take(s),
                _ => unreachable!(),
            };
            return text_node(text, role, message_phase, extra);
        }
    }
    if kind == "refusal" && obj.get("refusal").and_then(Value::as_str).is_some() {
        let extra_body = split_extra(obj, &["type", "refusal"]);
        let content = match obj.get_mut("refusal") {
            Some(Value::String(s)) => std::mem::take(s),
            _ => unreachable!(),
        };
        return Node::Refusal {
            logprobs: None,
            id: None,
            content,
            extra_body,
        };
    }
    if let Some(node) = audio_reference_node(obj, role) {
        return node;
    }
    if let Ok(Some(node)) = parse_compatible_media_node_mut(obj, role) {
        return retain_image_shape(node, obj);
    }
    let item_type = obj
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let id = obj.get("id").and_then(Value::as_str).map(str::to_owned);
    Node::ProviderItem {
        id,
        origin_protocol: ProviderProtocol::Responses,
        role,
        item_type,
        body: Value::Object(std::mem::take(obj)),
        extra_body: HashMap::from([(
            RESPONSES_CONTENT_PART_SHAPE_KEY.to_string(),
            Value::Bool(true),
        )]),
    }
}

pub(super) fn push_content_nodes_mut(
    out: &mut Vec<Node>,
    content: &mut Value,
    role: OrdinaryRole,
    message_phase: Option<&str>,
) {
    let values: &mut [Value] = match content {
        Value::Null => {
            // Anchor the message id, phase and envelope even when it has no parts.
            out.push(text_node(
                String::new(),
                role,
                message_phase,
                HashMap::from([(RESPONSES_INPUT_SHAPE_KEY.into(), Value::Null)]),
            ));
            return;
        }
        Value::Array(values) => values.as_mut_slice(),
        _ => std::slice::from_mut(content),
    };
    for value in values {
        match value {
            Value::String(text) => out.push(text_node(
                std::mem::take(text),
                role,
                message_phase,
                HashMap::new(),
            )),
            Value::Object(obj) => out.push(content_object_node_mut(obj, role, message_phase)),
            _ => {}
        }
    }
}

/// Decodes message `content` (a string, one part, or a part array) into ordinary nodes.
pub(super) fn push_content_nodes(
    out: &mut Vec<Node>,
    content: &Value,
    role: OrdinaryRole,
    message_phase: Option<&str>,
) {
    let values = match content {
        Value::Null => return,
        Value::Array(values) => values.as_slice(),
        _ => std::slice::from_ref(content),
    };
    for value in values {
        match value {
            Value::String(text) => {
                out.push(text_node(text.clone(), role, message_phase, HashMap::new()))
            }
            Value::Object(obj) => out.push(content_object_node(obj, role, message_phase)),
            _ => {}
        }
    }
}

pub(super) fn decode_tool_result_content(output: &Value) -> Vec<ToolResultContent> {
    let mut content = Vec::new();
    match output {
        Value::Array(items) => {
            for item in items {
                push_tool_result_part(&mut content, item);
            }
        }
        other => push_tool_result_part(&mut content, other),
    }
    content
}

fn push_tool_result_text(content: &mut Vec<ToolResultContent>, text: String) {
    if !text.is_empty() {
        content.push(ToolResultContent::Text {
            text,
            extra_body: HashMap::new(),
            cache_breakpoint: None,
        });
    }
}

fn push_tool_result_part(content: &mut Vec<ToolResultContent>, value: &Value) {
    let obj = match value {
        Value::String(text) => return push_tool_result_text(content, text.clone()),
        Value::Object(obj) => obj,
        other => return push_tool_result_text(content, value_to_text(other)),
    };

    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("");
    if matches!(kind, "input_text" | "output_text" | "text") {
        if let Some(text) = obj
            .get("text")
            .and_then(Value::as_str)
            .or_else(|| obj.get("content").and_then(Value::as_str))
        {
            content.push(ToolResultContent::Text {
                text: text.to_string(),
                extra_body: split_extra(obj, &["type", "text", "content"]),
                cache_breakpoint: None,
            });
        }
        return;
    }

    // Tool results carry no role; the node role is discarded below.
    let node = audio_reference_node(obj, OrdinaryRole::User).or_else(|| {
        parse_compatible_media_node(obj, OrdinaryRole::User)
            .ok()
            .flatten()
            .map(|node| retain_image_shape(node, obj))
    });
    let media = match node {
        Some(Node::Image {
            metadata,
            source,
            extra_body,
            ..
        }) => Some(ToolResultContent::Image {
            metadata,
            source,
            extra_body,
        }),
        Some(Node::File {
            metadata,
            source,
            extra_body,
            ..
        }) => Some(ToolResultContent::File {
            metadata,
            source,
            extra_body,
        }),
        // ToolResultContent has no audio variant; audio keeps its bytes as a file.
        Some(Node::Audio {
            metadata,
            source,
            mut extra_body,
            ..
        }) => {
            if kind == "input_audio" {
                extra_body.insert(RESPONSES_CONTENT_PART_SHAPE_KEY.into(), Value::from(kind));
            }
            Some(ToolResultContent::File {
                metadata,
                source: match source {
                    AudioSource::Base64 { media_type, data } => {
                        FileSource::Base64 { media_type, data }
                    }
                    AudioSource::Url { url } => FileSource::Url { url },
                },
                extra_body,
            })
        }
        _ => None,
    };
    content.push(media.unwrap_or_else(|| ToolResultContent::ProviderItem {
        origin_protocol: ProviderProtocol::Responses,
        item_type: kind.to_string(),
        body: value.clone(),
        extra_body: HashMap::new(),
    }));
}
