use super::*;
use serde::Serialize;
use serde::ser::SerializeMap;
use std::collections::BTreeMap;

/// AFF-5a canonical serializer for `urp::Node` that borrows every field and
/// writes `HashMap` extras in sorted key order so identical requests hash to
/// the same affinity key regardless of per-process `HashMap` randomization.
struct CanonicalAffinityNode<'a>(&'a urp::Node);

fn emit_opt<M: SerializeMap, T: Serialize>(
    map: &mut M,
    key: &'static str,
    value: &Option<T>,
) -> Result<(), M::Error> {
    if let Some(value) = value {
        map.serialize_entry(key, value)?;
    }
    Ok(())
}

fn emit_sorted_extra<M: SerializeMap>(
    map: &mut M,
    extra_body: &HashMap<String, Value>,
) -> Result<(), M::Error> {
    for (k, v) in sorted_extra(extra_body) {
        map.serialize_entry(k, v)?;
    }
    Ok(())
}

fn emit_media_fields<M: SerializeMap, T: Serialize>(
    map: &mut M,
    tag: &'static str,
    metadata: &urp::MediaMetadata,
    id: &Option<String>,
    role: urp::OrdinaryRole,
    source: &T,
    extra_body: &HashMap<String, Value>,
) -> Result<(), M::Error> {
    map.serialize_entry("type", tag)?;
    map.serialize_entry("metadata", metadata)?;
    emit_opt(map, "id", id)?;
    map.serialize_entry("role", &role)?;
    map.serialize_entry("source", source)?;
    emit_sorted_extra(map, extra_body)
}

struct CanonicalToolResultContentList<'a>(&'a [urp::ToolResultContent]);

impl Serialize for CanonicalToolResultContentList<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(canonical_affinity_tool_result_content))
    }
}

fn emit_reasoning_node<M: SerializeMap>(map: &mut M, node: &urp::Node) -> Result<(), M::Error> {
    let urp::Node::Reasoning {
        metadata,
        id,
        content,
        encrypted,
        summary,
        source,
        extra_body,
    } = node
    else {
        unreachable!()
    };
    map.serialize_entry("type", "reasoning")?;
    map.serialize_entry(
        "metadata",
        &CanonicalAffinityReasoningMetadata {
            redacted: metadata.redacted,
            downstream_only: metadata.downstream_only,
            chat_content: metadata.chat_content,
            summary_as_thinking: metadata.summary_as_thinking,
            item_id: &metadata.item_id,
            summary_parts: metadata
                .summary_parts
                .as_deref()
                .map(CanonicalAffinityReasoningParts),
            content_parts: metadata
                .content_parts
                .as_deref()
                .map(CanonicalAffinityReasoningParts),
        },
    )?;
    emit_opt(map, "id", id)?;
    emit_opt(map, "content", content)?;
    emit_opt(map, "encrypted", encrypted)?;
    emit_opt(map, "summary", summary)?;
    emit_opt(map, "source", source)?;
    emit_sorted_extra(map, extra_body)
}

fn emit_tool_call_or_result<M: SerializeMap>(
    map: &mut M,
    node: &urp::Node,
) -> Result<(), M::Error> {
    match node {
        urp::Node::ToolCall {
            namespace,
            signature,
            id,
            tool_type,
            call_id,
            name,
            arguments,
            extra_body,
            cache_breakpoint,
            ..
        } => {
            map.serialize_entry("type", "tool_call")?;
            map.serialize_entry("namespace", namespace)?;
            map.serialize_entry("signature", signature)?;
            emit_opt(map, "id", id)?;
            map.serialize_entry("tool_type", tool_type)?;
            map.serialize_entry("call_id", call_id)?;
            map.serialize_entry("name", name)?;
            map.serialize_entry("arguments", arguments)?;
            emit_opt(map, "cache_breakpoint", cache_breakpoint)?;
            emit_sorted_extra(map, extra_body)
        }
        urp::Node::ToolResult {
            signature,
            namespace,
            name,
            id,
            tool_type,
            call_id,
            is_error,
            content,
            extra_body,
            cache_breakpoint,
            ..
        } => {
            map.serialize_entry("type", "tool_result")?;
            map.serialize_entry("signature", signature)?;
            map.serialize_entry("namespace", namespace)?;
            map.serialize_entry("name", name)?;
            emit_opt(map, "id", id)?;
            map.serialize_entry("tool_type", tool_type)?;
            map.serialize_entry("call_id", call_id)?;
            map.serialize_entry("is_error", is_error)?;
            map.serialize_entry("content", &CanonicalToolResultContentList(content))?;
            emit_opt(map, "cache_breakpoint", cache_breakpoint)?;
            emit_sorted_extra(map, extra_body)
        }
        _ => unreachable!(),
    }
}

impl Serialize for CanonicalAffinityNode<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        match self.0 {
            urp::Node::Text {
                signature,
                citations,
                id,
                role,
                content,
                phase,
                extra_body,
                cache_breakpoint,
                ..
            } => {
                map.serialize_entry("type", "text")?;
                map.serialize_entry("signature", signature)?;
                map.serialize_entry("citations", citations)?;
                emit_opt(&mut map, "id", id)?;
                map.serialize_entry("role", role)?;
                map.serialize_entry("content", content)?;
                emit_opt(&mut map, "phase", phase)?;
                emit_opt(&mut map, "cache_breakpoint", cache_breakpoint)?;
                emit_sorted_extra(&mut map, extra_body)?;
            }
            urp::Node::Image {
                metadata,
                id,
                role,
                source,
                extra_body,
                ..
            } => emit_media_fields(&mut map, "image", metadata, id, *role, source, extra_body)?,
            urp::Node::Audio {
                metadata,
                id,
                role,
                source,
                extra_body,
                ..
            } => emit_media_fields(&mut map, "audio", metadata, id, *role, source, extra_body)?,
            urp::Node::File {
                metadata,
                id,
                role,
                source,
                extra_body,
                ..
            } => emit_media_fields(&mut map, "file", metadata, id, *role, source, extra_body)?,
            urp::Node::Refusal {
                id,
                content,
                extra_body,
                ..
            } => {
                map.serialize_entry("type", "refusal")?;
                emit_opt(&mut map, "id", id)?;
                map.serialize_entry("content", content)?;
                emit_sorted_extra(&mut map, extra_body)?;
            }
            node @ urp::Node::Reasoning { .. } => emit_reasoning_node(&mut map, node)?,
            node @ (urp::Node::ToolCall { .. } | urp::Node::ToolResult { .. }) => {
                emit_tool_call_or_result(&mut map, node)?;
            }
            urp::Node::ProviderItem {
                id,
                origin_protocol,
                role,
                item_type,
                body,
                extra_body,
            } => {
                map.serialize_entry("type", "provider_item")?;
                emit_opt(&mut map, "id", id)?;
                map.serialize_entry("origin_protocol", origin_protocol)?;
                map.serialize_entry("role", role)?;
                map.serialize_entry("item_type", item_type)?;
                map.serialize_entry("body", body)?;
                emit_sorted_extra(&mut map, extra_body)?;
            }
            urp::Node::NextDownstreamEnvelopeExtra { extra_body } => {
                map.serialize_entry("type", "next_downstream_envelope_extra")?;
                emit_sorted_extra(&mut map, extra_body)?;
            }
        }
        map.end()
    }
}

#[derive(Serialize)]
struct CanonicalAffinityReasoningMetadata<'a> {
    redacted: bool,
    downstream_only: bool,
    chat_content: bool,
    summary_as_thinking: bool,
    item_id: &'a Option<String>,
    summary_parts: Option<CanonicalAffinityReasoningParts<'a>>,
    content_parts: Option<CanonicalAffinityReasoningParts<'a>>,
}

struct CanonicalAffinityReasoningParts<'a>(&'a [urp::ReasoningTextPart]);

impl Serialize for CanonicalAffinityReasoningParts<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        #[derive(Serialize)]
        struct Entry<'a> {
            byte_length: usize,
            #[serde(flatten)]
            extra_body: BTreeMap<&'a String, &'a Value>,
        }
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for part in self.0 {
            sequence.serialize_element(&Entry {
                byte_length: part.byte_length,
                extra_body: sorted_extra(&part.extra_body),
            })?;
        }
        sequence.end()
    }
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum CanonicalAffinityToolResultContent<'a> {
    Text {
        text: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        cache_breakpoint: &'a Option<urp::CacheBreakpoint>,
        #[serde(flatten)]
        extra_body: BTreeMap<&'a String, &'a Value>,
    },
    Image {
        metadata: &'a urp::MediaMetadata,
        source: &'a ImageSource,
        #[serde(flatten)]
        extra_body: BTreeMap<&'a String, &'a Value>,
    },
    File {
        metadata: &'a urp::MediaMetadata,
        source: &'a urp::FileSource,
        #[serde(flatten)]
        extra_body: BTreeMap<&'a String, &'a Value>,
    },
    ProviderItem {
        origin_protocol: urp::ProviderProtocol,
        item_type: &'a str,
        body: &'a Value,
        #[serde(flatten)]
        extra_body: BTreeMap<&'a String, &'a Value>,
    },
}

fn sorted_extra(extra_body: &HashMap<String, Value>) -> BTreeMap<&String, &Value> {
    extra_body.iter().collect()
}

fn canonical_affinity_tool_result_content(
    content: &urp::ToolResultContent,
) -> CanonicalAffinityToolResultContent<'_> {
    match content {
        urp::ToolResultContent::Text {
            text,
            extra_body,
            cache_breakpoint,
        } => CanonicalAffinityToolResultContent::Text {
            text,
            cache_breakpoint,
            extra_body: sorted_extra(extra_body),
        },
        urp::ToolResultContent::Image {
            source,
            metadata,
            extra_body,
        } => CanonicalAffinityToolResultContent::Image {
            metadata,
            source,
            extra_body: sorted_extra(extra_body),
        },
        urp::ToolResultContent::File {
            source,
            metadata,
            extra_body,
        } => CanonicalAffinityToolResultContent::File {
            metadata,
            source,
            extra_body: sorted_extra(extra_body),
        },
        urp::ToolResultContent::ProviderItem {
            origin_protocol,
            item_type,
            body,
            extra_body,
        } => CanonicalAffinityToolResultContent::ProviderItem {
            origin_protocol: *origin_protocol,
            item_type,
            body,
            extra_body: sorted_extra(extra_body),
        },
    }
}

pub(super) fn canonical_affinity_node(node: &urp::Node) -> impl Serialize + '_ {
    CanonicalAffinityNode(node)
}

#[cfg(test)]
mod canonical_field_regressions {
    use super::*;

    fn fingerprint(node: Value) -> String {
        let request: urp::UrpRequest =
            serde_json::from_value(json!({"model":"m","input":[node]})).unwrap();
        affinity_prefix_hash(&request)
    }

    #[test]
    fn affinity_hash_distinguishes_typed_signatures_namespaces_and_media() {
        for (base, field, changed) in [
            (
                json!({"type":"text","role":"assistant","content":"same"}),
                "signature",
                json!("signature"),
            ),
            (
                json!({"type":"text","role":"assistant","content":"same"}),
                "citations",
                json!([urp::Citation::decode(
                    json!({"uri":"https://example.com"}),
                    urp::ProviderProtocol::Gemini
                )]),
            ),
            (
                json!({"type":"tool_call","call_id":"c","name":"run","arguments":"{}"}),
                "namespace",
                json!("functions"),
            ),
            (
                json!({"type":"tool_call","call_id":"c","name":"run","arguments":"{}"}),
                "signature",
                json!("signature"),
            ),
            (
                json!({"type":"tool_result","call_id":"c","content":[]}),
                "namespace",
                json!("functions"),
            ),
            (
                json!({"type":"tool_result","call_id":"c","content":[]}),
                "name",
                json!("run"),
            ),
            (
                json!({"type":"reasoning","content":"same"}),
                "metadata",
                json!({"redacted":true}),
            ),
        ] {
            let mut other = base.clone();
            other[field] = changed;
            assert_ne!(fingerprint(base), fingerprint(other), "missing {field}");
        }
        for kind in ["image", "audio", "file"] {
            let base = json!({"type":kind,"role":"assistant","source":{"type":"base64","media_type":"image/png","data":"bytes"}});
            let mut changed = base.clone();
            changed["metadata"] = json!({"signature":"new","media_type":"image/png","transcript":"words","expires_at":20});
            assert_ne!(
                fingerprint(base),
                fingerprint(changed),
                "missing {kind} metadata"
            );
        }
    }

    #[test]
    fn affinity_reasoning_part_unknown_fields_have_stable_order() {
        let left: urp::Node = serde_json::from_value(json!({"type":"reasoning","content":"same","metadata":{"content_parts":[{"byte_length":4,"z":3,"a":1,"m":2}]}})).unwrap();
        let right: urp::Node = serde_json::from_value(json!({"type":"reasoning","content":"same","metadata":{"content_parts":[{"m":2,"a":1,"z":3,"byte_length":4}]}})).unwrap();
        assert_eq!(
            serde_json::to_string(&canonical_affinity_node(&left)).unwrap(),
            serde_json::to_string(&canonical_affinity_node(&right)).unwrap()
        );
    }
}
