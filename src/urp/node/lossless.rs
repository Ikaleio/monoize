use super::super::CacheBreakpoint;
use super::{FileSource, ImageSource, MediaMetadata, Node, ProviderProtocol, ToolResultContent};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

const NODE_SHADOWED_EXTRA_KEY: &str = "_monoize_node_extra";

const RESERVED_TOOL_RESULT_TEXT: &[&str] = &["type", "text", "cache_breakpoint"];
const RESERVED_TOOL_RESULT_MEDIA: &[&str] = &["type", "metadata", "source"];
const RESERVED_TOOL_RESULT_PROVIDER_ITEM: &[&str] =
    &["type", "origin_protocol", "item_type", "body"];

fn is_shadowed_key(key: &str, reserved: &[&str]) -> bool {
    key == NODE_SHADOWED_EXTRA_KEY || reserved.contains(&key)
}

fn has_shadowed_key(extra: &HashMap<String, Value>, reserved: &[&str]) -> bool {
    if extra.is_empty() {
        return false;
    }
    if extra.len() <= reserved.len() {
        extra.keys().any(|key| is_shadowed_key(key, reserved))
    } else {
        extra.contains_key(NODE_SHADOWED_EXTRA_KEY)
            || reserved.iter().any(|key| extra.contains_key(*key))
    }
}

struct ShadowedEntries<'a> {
    extra: &'a HashMap<String, Value>,
    reserved: &'static [&'static str],
}

impl Serialize for ShadowedEntries<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        for (key, value) in self.extra {
            if is_shadowed_key(key, self.reserved) {
                map.serialize_entry(key, value)?;
            }
        }
        map.end()
    }
}

/// Escapes `extra_body` entries whose key collides with a typed `Node` or
/// `ToolResultContent` field (or with `NODE_SHADOWED_EXTRA_KEY` itself) so
/// flattened JSON serialization never emits duplicate keys, never replays
/// absent/deleted typed fields from `extra_body`, and roundtrips losslessly
/// without cloning.
pub(super) struct SafeNodeExtra<'a> {
    extra: &'a HashMap<String, Value>,
    reserved: &'static [&'static str],
}

impl<'a> SafeNodeExtra<'a> {
    pub(super) fn new(
        extra: &'a HashMap<String, Value>,
        reserved: &'static [&'static str],
    ) -> Self {
        Self { extra, reserved }
    }
}

impl Serialize for SafeNodeExtra<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        if !has_shadowed_key(self.extra, self.reserved) {
            return self.extra.serialize(serializer);
        }
        let mut map = serializer.serialize_map(None)?;
        for (key, value) in self.extra {
            if !is_shadowed_key(key, self.reserved) {
                map.serialize_entry(key, value)?;
            }
        }
        map.serialize_entry(
            NODE_SHADOWED_EXTRA_KEY,
            &ShadowedEntries {
                extra: self.extra,
                reserved: self.reserved,
            },
        )?;
        map.end()
    }
}

pub(super) fn restore_shadowed_extra(extra_body: &mut HashMap<String, Value>) {
    if let Some(Value::Object(shadowed)) = extra_body.remove(NODE_SHADOWED_EXTRA_KEY) {
        for (key, value) in shadowed {
            extra_body.insert(key, value);
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToolResultContentSer<'a> {
    Text {
        text: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        cache_breakpoint: &'a Option<CacheBreakpoint>,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
    Image {
        metadata: &'a MediaMetadata,
        source: &'a ImageSource,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
    File {
        metadata: &'a MediaMetadata,
        source: &'a FileSource,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
    ProviderItem {
        origin_protocol: ProviderProtocol,
        item_type: &'a str,
        body: &'a Value,
        #[serde(flatten)]
        extra_body: SafeNodeExtra<'a>,
    },
}

impl Serialize for ToolResultContent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let ser = match self {
            ToolResultContent::Text {
                text,
                cache_breakpoint,
                extra_body,
            } => ToolResultContentSer::Text {
                text,
                cache_breakpoint,
                extra_body: SafeNodeExtra::new(extra_body, RESERVED_TOOL_RESULT_TEXT),
            },
            ToolResultContent::Image {
                metadata,
                source,
                extra_body,
            } => ToolResultContentSer::Image {
                metadata,
                source,
                extra_body: SafeNodeExtra::new(extra_body, RESERVED_TOOL_RESULT_MEDIA),
            },
            ToolResultContent::File {
                metadata,
                source,
                extra_body,
            } => ToolResultContentSer::File {
                metadata,
                source,
                extra_body: SafeNodeExtra::new(extra_body, RESERVED_TOOL_RESULT_MEDIA),
            },
            ToolResultContent::ProviderItem {
                origin_protocol,
                item_type,
                body,
                extra_body,
            } => ToolResultContentSer::ProviderItem {
                origin_protocol: *origin_protocol,
                item_type,
                body,
                extra_body: SafeNodeExtra::new(extra_body, RESERVED_TOOL_RESULT_PROVIDER_ITEM),
            },
        };
        ser.serialize(serializer)
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToolResultContentDe {
    Text {
        text: String,
        #[serde(default)]
        cache_breakpoint: Option<CacheBreakpoint>,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
    Image {
        #[serde(default)]
        metadata: MediaMetadata,
        source: ImageSource,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
    File {
        #[serde(default)]
        metadata: MediaMetadata,
        source: FileSource,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
    ProviderItem {
        origin_protocol: ProviderProtocol,
        item_type: String,
        body: Value,
        #[serde(flatten)]
        extra_body: HashMap<String, Value>,
    },
}

impl<'de> Deserialize<'de> for ToolResultContent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut part = match ToolResultContentDe::deserialize(deserializer)? {
            ToolResultContentDe::Text {
                text,
                cache_breakpoint,
                extra_body,
            } => ToolResultContent::Text {
                text,
                cache_breakpoint,
                extra_body,
            },
            ToolResultContentDe::Image {
                metadata,
                source,
                extra_body,
            } => ToolResultContent::Image {
                metadata,
                source,
                extra_body,
            },
            ToolResultContentDe::File {
                metadata,
                source,
                extra_body,
            } => ToolResultContent::File {
                metadata,
                source,
                extra_body,
            },
            ToolResultContentDe::ProviderItem {
                origin_protocol,
                item_type,
                body,
                extra_body,
            } => ToolResultContent::ProviderItem {
                origin_protocol,
                item_type,
                body,
                extra_body,
            },
        };
        restore_shadowed_extra(part.extra_body_mut());
        Ok(part)
    }
}

/// Losslessly serializes borrowed URP `Node`s into compact JSON bytes without
/// cloning any `Node`, string, collection, or `extra_body` entry.
///
/// Both `Node` and nested `ToolResultContent` serialize through `SafeNodeExtra`,
/// isolating reserved-key collisions and preserving absent/deleted typed fields.
pub fn encode_lossless_nodes(nodes: &[&Node]) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(nodes)
}

/// Decodes URP `Node`s previously encoded by `encode_lossless_nodes`, restoring
/// shadowed `extra_body` keys on both `Node` and nested `ToolResultContent`.
pub fn decode_lossless_nodes(bytes: &[u8]) -> Option<Vec<Node>> {
    serde_json::from_slice(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::urp::{
        CacheBreakpointOwner, CacheBreakpointWire, MediaResource, OrdinaryRole, ReasoningMetadata,
        ToolCallType,
    };
    use serde_json::json;

    #[test]
    fn reasoning_reserved_key_collision_and_deleted_typed_fields_roundtrip() {
        let node = Node::Reasoning {
            metadata: ReasoningMetadata {
                item_id: Some("rs_typed".into()),
                redacted: true,
                ..ReasoningMetadata::default()
            },
            id: Some("node_1".into()),
            content: None,
            encrypted: None,
            summary: None,
            source: None,
            extra_body: HashMap::from([
                ("metadata".into(), json!({"wire": "native_meta", "n": 7})),
                ("content".into(), json!("stale_deleted_content")),
                ("summary".into(), json!("stale_deleted_summary")),
                ("type".into(), json!("custom_wire_type")),
                ("unknown_wire_field".into(), json!({"nested": [1, 2, 3]})),
                (NODE_SHADOWED_EXTRA_KEY.into(), json!({"literal": true})),
            ]),
        };

        let bytes = encode_lossless_nodes(&[&node]).expect("encode reasoning");
        let decoded = decode_lossless_nodes(&bytes).expect("decode reasoning");
        assert_eq!(decoded, vec![node.clone()]);

        // Verify typed deletion/absence was preserved and never replayed from extra_body.
        let Node::Reasoning {
            content,
            summary,
            encrypted,
            metadata,
            extra_body,
            ..
        } = &decoded[0]
        else {
            panic!("expected Reasoning");
        };
        assert_eq!(content, &None);
        assert_eq!(summary, &None);
        assert_eq!(encrypted, &None);
        assert!(metadata.redacted);
        assert_eq!(metadata.item_id.as_deref(), Some("rs_typed"));
        assert_eq!(
            extra_body["metadata"],
            json!({"wire": "native_meta", "n": 7})
        );
        assert_eq!(extra_body["content"], json!("stale_deleted_content"));
        assert_eq!(extra_body["type"], json!("custom_wire_type"));
        assert_eq!(
            extra_body["unknown_wire_field"],
            json!({"nested": [1, 2, 3]})
        );
        assert_eq!(
            extra_body[NODE_SHADOWED_EXTRA_KEY],
            json!({"literal": true})
        );

        // Verify direct Node serde matches lossless codec identically.
        let direct: Node = serde_json::from_slice(&serde_json::to_vec(&node).unwrap()).unwrap();
        assert_eq!(direct, node);
    }

    #[test]
    fn nested_tool_result_content_extras_with_collisions_and_absent_fields_roundtrip() {
        let file_meta = MediaMetadata {
            filename: Some("report.pdf".into()),
            resource: Some(MediaResource {
                protocol: ProviderProtocol::Responses,
                provider_id: Some("prov-a".into()),
                channel_id: Some("chan-a".into()),
                credential_scope: Some("cred-a".into()),
            }),
            ..MediaMetadata::default()
        };
        let node = Node::ToolResult {
            signature: None,
            namespace: None,
            name: None,
            id: Some("tr_1".into()),
            tool_type: ToolCallType::Function,
            call_id: "call_1".into(),
            is_error: false,
            cache_breakpoint: Some(CacheBreakpoint {
                ttl: Some("5m".into()),
                origin: ProviderProtocol::Messages,
                wire: CacheBreakpointWire::CacheControl,
                owner: CacheBreakpointOwner::Carrier,
                anthropic_rule: false,
                extra_body: std::collections::BTreeMap::new(),
            }),
            content: vec![
                ToolResultContent::Text {
                    text: "ok".into(),
                    cache_breakpoint: None,
                    extra_body: HashMap::from([
                        ("type".into(), json!("input_text")),
                        ("text".into(), json!("wire_text")),
                        ("cache_breakpoint".into(), json!({"stale": true})),
                        ("custom_text_field".into(), json!(99)),
                    ]),
                },
                ToolResultContent::File {
                    metadata: file_meta,
                    source: FileSource::FileId {
                        file_id: "file_123".into(),
                    },
                    extra_body: HashMap::from([
                        ("metadata".into(), json!({"wire_meta": 1})),
                        ("source".into(), json!("wire_source")),
                        ("type".into(), json!("input_file")),
                        (NODE_SHADOWED_EXTRA_KEY.into(), json!("raw_sentinel")),
                        ("extra_flag".into(), json!(true)),
                    ]),
                },
                ToolResultContent::Image {
                    metadata: MediaMetadata::default(),
                    source: ImageSource::Url {
                        url: "https://example.com/a.png".into(),
                        detail: Some("high".into()),
                    },
                    extra_body: HashMap::from([
                        ("metadata".into(), json!("img_wire_meta")),
                        ("unknown_img".into(), json!("kept")),
                    ]),
                },
                ToolResultContent::ProviderItem {
                    origin_protocol: ProviderProtocol::Responses,
                    item_type: "custom_part".into(),
                    body: json!({"k": "v"}),
                    extra_body: HashMap::from([
                        ("body".into(), json!("colliding_body")),
                        ("origin_protocol".into(), json!("other")),
                        ("item_type".into(), json!("other_type")),
                        ("extra_pi".into(), json!(123)),
                    ]),
                },
            ],
            extra_body: HashMap::from([
                ("name".into(), json!("deleted_tool_name")),
                ("content".into(), json!("wire_content")),
                ("is_error".into(), json!(true)),
                ("unknown_tr".into(), json!("yes")),
            ]),
        };

        let bytes = encode_lossless_nodes(&[&node]).expect("encode tool_result");
        let decoded = decode_lossless_nodes(&bytes).expect("decode tool_result");
        assert_eq!(decoded, vec![node.clone()]);

        let Node::ToolResult {
            name,
            is_error,
            content,
            ..
        } = &decoded[0]
        else {
            panic!("expected ToolResult");
        };
        assert_eq!(name, &None);
        assert!(!*is_error);
        let ToolResultContent::Text {
            cache_breakpoint,
            extra_body,
            ..
        } = &content[0]
        else {
            panic!("expected Text");
        };
        assert_eq!(cache_breakpoint, &None);
        assert_eq!(extra_body["cache_breakpoint"], json!({"stale": true}));
    }

    #[test]
    fn empty_slice_encodes_as_two_byte_json_array_and_text_preserves_role_and_unknowns() {
        let empty = encode_lossless_nodes(&[]).expect("encode empty");
        assert_eq!(empty, b"[]");
        assert_eq!(decode_lossless_nodes(&empty), Some(Vec::new()));

        let mut text = Node::text(OrdinaryRole::User, "hello");
        text.extra_body_mut()
            .insert("phase".into(), json!("deleted_phase"));
        text.extra_body_mut()
            .insert("role".into(), json!("assistant"));
        text.extra_body_mut()
            .insert("vendor_ext".into(), json!("v1"));
        let bytes = encode_lossless_nodes(&[&text]).expect("encode text");
        let decoded = decode_lossless_nodes(&bytes).expect("decode text");
        assert_eq!(decoded, vec![text]);
    }
}
