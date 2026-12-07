//! Scalar Chat reasoning (`reasoning`, `reasoning_content`, `reasoning_opaque`, and reasoning
//! content blocks) and the PC7h completion of reasoning nodes.

use super::state::ChatStreamState;
use crate::error::AppResult;
use crate::urp::capabilities::MappedChatReasoning;
use crate::urp::{
    CHAT_REASONING_SURFACE_EXTRA_KEY, CHAT_REASONING_SURFACE_REASONING,
    CHAT_REASONING_SURFACE_REASONING_CONTENT, CHAT_REASONING_SURFACE_REASONING_OPAQUE, Node,
    NodeDelta, NodeHeader, ReasoningMetadata, synthetic_reasoning_id,
};
use serde_json::Value;
use std::collections::HashMap;

/// Scalar reasoning of the message. The accumulators stay cumulative across PC7h segments so a
/// terminal snapshot can extend them by suffix; the offsets mark where the open segment starts.
#[derive(Default)]
pub(super) struct ScalarReasoning {
    pub(super) text: String,
    pub(super) summary: String,
    pub(super) encrypted: String,
    text_start: usize,
    summary_start: usize,
    encrypted_start: usize,
    mapped_encrypted: Option<Value>,
    pub(super) mapped_encrypted_seen: bool,
    pub(super) open: Option<u32>,
    /// Latest provider `format` of the open segment.
    source: Option<String>,
    /// Highest-ranked scalar field that fed the open segment.
    surface: Option<&'static str>,
}

impl ScalarReasoning {
    /// Records `format` as the segment source and returns the segment source. OpenRouter's own
    /// `openrouter` format names no upstream source.
    fn resolve_source(&mut self, format: Option<&str>) -> Option<String> {
        if let Some(format) = format.filter(|format| !format.is_empty() && *format != "openrouter")
        {
            self.source = Some(format.to_string());
        }
        self.source.clone()
    }

    /// Records the fragment's scalar surface on the segment and returns the event extras for it.
    fn surface_extra(&mut self, surface: Option<&'static str>) -> HashMap<String, Value> {
        let Some(surface) = surface else {
            return HashMap::new();
        };
        if self
            .surface
            .is_none_or(|current| surface_rank(surface) > surface_rank(current))
        {
            self.surface = Some(surface);
        }
        HashMap::from([(
            CHAT_REASONING_SURFACE_EXTRA_KEY.to_string(),
            Value::String(surface.to_string()),
        )])
    }

    /// A terminal `reasoning_opaque` replaces the opaque payload atomically. Returns the suffix
    /// to stream when the snapshot extends the streamed payload.
    pub(super) fn apply_encrypted_snapshot(&mut self, snapshot: &str) -> Option<String> {
        if let Some(suffix) = snapshot_suffix(&self.encrypted, snapshot) {
            return Some(suffix.to_string());
        }
        if self.encrypted != snapshot {
            self.encrypted.clear();
            self.encrypted.push_str(snapshot);
        }
        None
    }

    /// The open segment as a node; the next segment starts after it.
    pub(super) fn take_segment(&mut self) -> Node {
        let segment = |all: &str, start: usize| {
            Some(all.get(start..).unwrap_or_default())
                .filter(|segment| !segment.is_empty())
                .map(str::to_string)
        };
        let node = Node::Reasoning {
            metadata: Default::default(),
            id: Some(synthetic_reasoning_id()),
            content: segment(&self.text, self.text_start),
            encrypted: self
                .mapped_encrypted
                .take()
                .or_else(|| segment(&self.encrypted, self.encrypted_start).map(Value::String)),
            summary: segment(&self.summary, self.summary_start),
            source: self.source.take(),
            extra_body: self
                .surface
                .take()
                .map(|surface| {
                    HashMap::from([(
                        CHAT_REASONING_SURFACE_EXTRA_KEY.to_string(),
                        Value::String(surface.to_string()),
                    )])
                })
                .unwrap_or_default(),
        };
        self.text_start = self.text.len();
        self.summary_start = self.summary.len();
        self.encrypted_start = self.encrypted.len();
        node
    }
}

impl ChatStreamState<'_> {
    pub(super) fn allows_builtin_reasoning(&self, key: &str) -> bool {
        self.wire_paths
            .as_ref()
            .is_none_or(|paths| paths.allows_builtin_reasoning(key))
    }

    pub(super) async fn on_reasoning_delta(
        &mut self,
        delta: &Value,
        mapped: MappedChatReasoning<'_>,
    ) -> AppResult<()> {
        let details = delta
            .get("reasoning_details")
            .filter(|_| self.allows_builtin_reasoning("reasoning_details"))
            .and_then(Value::as_array)
            .filter(|details| !details.is_empty());
        if let Some(details) = details {
            self.on_reasoning_details(details).await?;
        }
        let field = |key| {
            if !self.allows_builtin_reasoning(key) {
                return None;
            }
            let value = delta.get(key)?;
            if details.is_some_and(|details| scalar_repeats_detail(key, value, details)) {
                return None;
            }
            value.as_str().filter(|text| !text.is_empty())
        };
        let reasoning = field("reasoning");
        let reasoning_content = field("reasoning_content").filter(|text| Some(*text) != reasoning);
        let reasoning_opaque = field("reasoning_opaque");
        if reasoning.is_some() || reasoning_content.is_some() || reasoning_opaque.is_some() {
            self.close_refusal().await?;
            self.close_text().await?;
        }
        if let Some(text) = reasoning {
            self.push_reasoning_text(text, None, Some(CHAT_REASONING_SURFACE_REASONING))
                .await?;
        }
        if let Some(text) = reasoning_content {
            self.push_reasoning_text(text, None, Some(CHAT_REASONING_SURFACE_REASONING_CONTENT))
                .await?;
        }
        if let Some(sig) = reasoning_opaque {
            self.push_reasoning_encrypted(
                &Value::String(sig.to_string()),
                None,
                Some(CHAT_REASONING_SURFACE_REASONING_OPAQUE),
            )
            .await?;
        }
        self.push_mapped_reasoning(mapped).await
    }

    pub(super) async fn push_mapped_reasoning(
        &mut self,
        mapped: MappedChatReasoning<'_>,
    ) -> AppResult<()> {
        let mut encrypted = mapped
            .encrypted
            .filter(|_| !self.reasoning.mapped_encrypted_seen);
        if let Some(signature) = encrypted {
            self.reasoning.mapped_encrypted_seen = true;
            if self.attach_detail_signature(signature).await? {
                encrypted = None;
            }
        }
        if mapped.content.is_none() && mapped.summary.is_none() && encrypted.is_none() {
            return Ok(());
        }
        self.close_refusal().await?;
        self.close_text().await?;
        let node_index = self.reasoning_node(HashMap::new()).await?;
        if let Some(content) = mapped.content {
            self.reasoning.text.push_str(content);
        }
        if let Some(summary) = mapped.summary {
            self.reasoning.summary.push_str(summary);
        }
        let encrypted = encrypted.map(|sig| Value::String(sig.to_owned()));
        if let Some(encrypted) = &encrypted {
            self.reasoning.mapped_encrypted = Some(encrypted.clone());
        }
        let event_extra = self.take_delta_extra();
        self.send_delta(
            node_index,
            NodeDelta::Reasoning {
                metadata: ReasoningMetadata {
                    atomic_encrypted: encrypted.is_some(),
                    ..Default::default()
                },
                content: mapped.content.map(str::to_owned),
                encrypted,
                summary: mapped.summary.map(str::to_owned),
                source: None,
            },
            event_extra,
        )
        .await
    }

    async fn reasoning_node(&mut self, extra_body: HashMap<String, Value>) -> AppResult<u32> {
        if let Some(node_index) = self.reasoning.open {
            return Ok(node_index);
        }
        let header = NodeHeader::Reasoning {
            metadata: Default::default(),
            id: None,
        };
        let node_index = self.start_node(header, extra_body).await?;
        self.reasoning.open = Some(node_index);
        Ok(node_index)
    }

    pub(super) async fn push_reasoning_text(
        &mut self,
        content: &str,
        format: Option<&str>,
        surface: Option<&'static str>,
    ) -> AppResult<()> {
        if content.is_empty() {
            return Ok(());
        }
        let source = self.reasoning.resolve_source(format);
        let surface_extra = self.reasoning.surface_extra(surface);
        let mut event_extra = self.take_delta_extra();
        event_extra.extend(surface_extra.clone());
        let node_index = self.reasoning_node(surface_extra).await?;
        self.reasoning.text.push_str(content);
        let delta = NodeDelta::Reasoning {
            metadata: Default::default(),
            content: Some(content.to_string()),
            encrypted: None,
            summary: None,
            source,
        };
        self.send_delta(node_index, delta, event_extra).await
    }

    pub(super) async fn push_reasoning_encrypted(
        &mut self,
        encrypted: &Value,
        format: Option<&str>,
        surface: Option<&'static str>,
    ) -> AppResult<()> {
        if encrypted.is_null() {
            return Ok(());
        }
        let payload = encrypted
            .as_str()
            .map_or_else(|| encrypted.to_string(), str::to_string);
        if payload.is_empty() {
            return Ok(());
        }
        let source = self.reasoning.resolve_source(format);
        let surface_extra = self.reasoning.surface_extra(surface);
        let mut event_extra = self.take_delta_extra();
        event_extra.extend(surface_extra.clone());
        let node_index = self.reasoning_node(surface_extra).await?;
        self.reasoning.encrypted.push_str(&payload);
        let delta = NodeDelta::Reasoning {
            metadata: Default::default(),
            content: None,
            encrypted: Some(encrypted.clone()),
            summary: None,
            source,
        };
        self.send_delta(node_index, delta, event_extra).await
    }

    pub(super) async fn push_reasoning_summary(
        &mut self,
        summary: &str,
        format: Option<&str>,
    ) -> AppResult<()> {
        if summary.is_empty() {
            return Ok(());
        }
        let source = self.reasoning.resolve_source(format);
        self.reasoning.summary.push_str(summary);
        let event_extra = self.take_delta_extra();
        let node_index = self.reasoning_node(HashMap::new()).await?;
        let delta = NodeDelta::Reasoning {
            metadata: Default::default(),
            content: None,
            encrypted: None,
            summary: Some(summary.to_string()),
            source,
        };
        self.send_delta(node_index, delta, event_extra).await
    }

    /// A switch to visible output ends even an unsigned thinking block. A later signature
    /// can start a new segment; it cannot hold the rest of the response behind this one.
    pub(super) async fn close_reasoning(&mut self) -> AppResult<()> {
        let mut completed = Vec::new();
        if let Some(node_index) = self.reasoning.open.take() {
            let node = self.reasoning.take_segment();
            self.closed.push((node_index, node.clone()));
            completed.push((node_index, node));
        }
        for detail in self
            .details
            .iter_mut()
            .rev()
            .take_while(|detail| !detail.done)
        {
            detail.done = true;
            completed.push((detail.node_index, detail.node.clone()));
        }
        completed.sort_by_key(|(node_index, _)| *node_index);
        for (node_index, node) in completed {
            self.send_done(node_index, node).await?;
        }
        Ok(())
    }
}

/// The suffix by which `snapshot` extends `streamed`, if any.
pub(super) fn snapshot_suffix<'a>(streamed: &str, snapshot: &'a str) -> Option<&'a str> {
    snapshot
        .strip_prefix(streamed)
        .filter(|suffix| !suffix.is_empty())
}

fn surface_rank(surface: &str) -> u8 {
    match surface {
        CHAT_REASONING_SURFACE_REASONING_CONTENT => 3,
        CHAT_REASONING_SURFACE_REASONING => 2,
        _ => 1,
    }
}

/// CHAT-4b: beside `reasoning_details`, scalar `reasoning` is a view of the chunk's details, and
/// a `reasoning_content` or `reasoning_opaque` equal to a detail payload repeats that detail.
fn scalar_repeats_detail(key: &str, value: &Value, details: &[Value]) -> bool {
    let (detail_type, payload_key) = match key {
        "reasoning" => return true,
        "reasoning_content" => ("reasoning.text", "text"),
        "reasoning_opaque" => ("reasoning.encrypted", "data"),
        _ => return false,
    };
    value.as_str().is_some_and(|value| {
        details.iter().any(|detail| {
            detail["type"].as_str() == Some(detail_type)
                && detail[payload_key].as_str() == Some(value)
        })
    })
}
