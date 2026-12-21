use super::{
    CHAT_REASONING_DETAIL_EXTRA_KEY, Node, NodeDelta, NodeHeader, ProviderProtocol,
    ReasoningMetadata, ToolResultContent, UrpResponse, UrpStreamEvent,
    encode::gemini::has_gemini_signature_provenance, tool_signature,
};
use crate::payload::{self, JsonInput, ReadError, SpoolWriter};
use base64::{
    Engine as _, engine::general_purpose::URL_SAFE_NO_PAD, read::DecoderReader,
    write::EncoderWriter,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{self, Read};

/// Prefix for the signature sigil used to smuggle a reasoning item id through an
/// Anthropic `thinking` / `redacted_thinking` block when the downstream client (Claude Code, etc.)
/// is known to strip unknown content-block fields. Format:
///   `mz1.<item_id>.<original_signature>`
/// The sigil is only attached when encoding reasoning toward the **downstream** (response encode).
/// When encoding toward an **upstream** request, a sigil-encoded signature is unwrapped so that the
/// upstream receives only the original opaque payload. See
/// `spec/unified_responses_proxy.spec.md` DM5.2 / PM5b.
const REASONING_SIGNATURE_SIGIL_PREFIX: &str = "mz1.";

pub const REASONING_ENVELOPE_PREFIX: &str = "mz2.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReasoningEnvelope {
    pub v: u8,
    pub provider_type: String,
    pub model: String,
    pub item_id: Option<String>,
    pub payload: Value,
}

/// Wrap `(item_id, signature)` into a sigil string suitable for smuggling through a downstream
/// Anthropic `thinking.signature` or `redacted_thinking.data` field. Returns `None` when either
/// input is empty.
pub fn wrap_reasoning_signature_with_item_id(item_id: &str, signature: &str) -> Option<String> {
    if item_id.is_empty() || signature.is_empty() {
        return None;
    }
    if signature.starts_with(REASONING_SIGNATURE_SIGIL_PREFIX) {
        return Some(signature.to_string());
    }
    Some(format!(
        "{REASONING_SIGNATURE_SIGIL_PREFIX}{item_id}.{signature}"
    ))
}

/// Parse a sigil-encoded signature string into `(item_id, original_signature)`. Returns `None`
/// when the input is not sigil-encoded or is malformed. The item id segment is the substring
/// between the prefix and the first `.`; everything after that `.` is the original signature
/// returned verbatim.
pub fn unwrap_reasoning_signature_sigil(signature: &str) -> Option<(String, String)> {
    let rest = signature.strip_prefix(REASONING_SIGNATURE_SIGIL_PREFIX)?;
    let dot = rest.find('.')?;
    let id = &rest[..dot];
    let original = &rest[dot + 1..];
    if id.is_empty() || original.is_empty() {
        return None;
    }
    Some((id.to_string(), original.to_string()))
}

/// If `signature` is sigil-encoded, return the original signature. Otherwise return it unchanged.
pub fn strip_reasoning_signature_sigil(signature: &str) -> String {
    unwrap_reasoning_signature_sigil(signature)
        .map(|(_, original)| original)
        .unwrap_or_else(|| signature.to_string())
}

/// Decodes a recognized reasoning envelope, including request-scoped disk-backed values.
pub fn parse_reasoning_envelope(value: &Value) -> io::Result<Option<ReasoningEnvelope>> {
    let Some(raw) = value.as_str() else {
        return Ok(None);
    };
    if payload::has_large_text(raw) {
        return Ok(parse_disk_envelope(raw)?.filter(valid_v2_envelope));
    }
    if let Some(encoded) = raw.strip_prefix(REASONING_ENVELOPE_PREFIX) {
        return Ok(URL_SAFE_NO_PAD
            .decode(encoded)
            .ok()
            .and_then(|decoded| serde_json::from_slice(&decoded).ok())
            .filter(valid_v2_envelope));
    }

    Ok(
        unwrap_reasoning_signature_sigil(raw).map(|(item_id, payload)| ReasoningEnvelope {
            v: 1,
            provider_type: String::new(),
            model: String::new(),
            item_id: Some(item_id),
            payload: Value::String(payload),
        }),
    )
}

fn valid_v2_envelope(envelope: &ReasoningEnvelope) -> bool {
    envelope.v == 2 && !envelope.provider_type.is_empty() && !envelope.model.is_empty()
}

fn parse_disk_envelope(raw: &str) -> io::Result<Option<ReasoningEnvelope>> {
    let mut reader = payload::text_reader(raw)?;
    let mut prefix = [0; REASONING_ENVELOPE_PREFIX.len()];
    reader.read_exact(&mut prefix)?;
    if prefix != REASONING_ENVELOPE_PREFIX.as_bytes() {
        return Ok(None);
    }
    let scope = payload::current().expect("large text has an owning payload");
    let mut input = JsonInput::new(scope);
    let mut decoder = DecoderReader::new(reader, &URL_SAFE_NO_PAD);
    let mut buffer = vec![0; payload::CHUNK];
    loop {
        let count = match decoder.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::InvalidData => return Ok(None),
            Err(error) => return Err(error),
        };
        if let Err(error) = input.push(&buffer[..count]) {
            return match error {
                ReadError::Invalid(_) | ReadError::JsonLimit { .. } => Ok(None),
                error => Err(io::Error::other(error)),
            };
        }
    }
    match input.finish() {
        Ok(value) => Ok(serde_json::from_value(value).ok()),
        Err(ReadError::Invalid(_) | ReadError::JsonLimit { .. }) => Ok(None),
        Err(error) => Err(io::Error::other(error)),
    }
}

fn reasoning_envelope_matches(
    envelope: &ReasoningEnvelope,
    provider_type: &str,
    model: &str,
) -> bool {
    // PR4c.6: Anthropic drops thinking the current model cannot read and requires an unbroken
    // replay, so Messages-to-Messages replay ignores the model.
    envelope.v == 1
        || (envelope.provider_type == provider_type
            && (provider_type == "messages" || envelope.model == model))
}

fn wrap_reasoning_payload(
    encrypted: &mut Option<Value>,
    item_id: Option<&str>,
    provider_type: &str,
    model: &str,
) -> io::Result<()> {
    if let Some(payload) = encrypted.take() {
        *encrypted = Some(wrap_reasoning_value(
            payload,
            item_id,
            provider_type,
            model,
        )?);
    }
    Ok(())
}

fn wrap_reasoning_value(
    payload: Value,
    item_id: Option<&str>,
    provider_type: &str,
    model: &str,
) -> io::Result<Value> {
    if !encrypted_value_is_non_empty(&payload) || parse_reasoning_envelope(&payload)?.is_some() {
        return Ok(payload);
    }

    let envelope = ReasoningEnvelope {
        v: 2,
        provider_type: provider_type.to_string(),
        model: model.to_string(),
        item_id: item_id.filter(|id| !id.is_empty()).map(str::to_string),
        payload,
    };
    let encoded = if payload::contains_large(&envelope.payload) {
        let scope = payload::current().expect("large text has an owning payload");
        let mut writer = EncoderWriter::new(SpoolWriter::new()?, &URL_SAFE_NO_PAD);
        payload::write_json(&mut writer, &serde_json::to_value(envelope)?, Some(&scope))?;
        scope.insert(writer.finish()?.finish()?)
    } else {
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&envelope)?)
    };
    Ok(Value::String(format!(
        "{REASONING_ENVELOPE_PREFIX}{encoded}"
    )))
}

fn wrap_reasoning_node_envelope(
    node: &mut Node,
    provider_type: &str,
    model: &str,
) -> io::Result<()> {
    if let Node::Image {
        id: Some(id),
        metadata,
        ..
    } = node
    {
        return wrap_reasoning_payload(
            &mut metadata.signature,
            Some(&tool_signature::image_signature_id(id)),
            provider_type,
            model,
        );
    }
    if let Node::ToolCall {
        call_id, signature, ..
    } = node
    {
        return wrap_reasoning_payload(
            signature,
            Some(&tool_signature::signature_item_id(call_id)),
            provider_type,
            model,
        );
    }
    if let Node::Reasoning {
        id,
        encrypted,
        extra_body,
        ..
    } = node
    {
        extra_body.remove("encrypted_content");
        wrap_reasoning_payload(encrypted, id.as_deref(), provider_type, model)?;
    }
    Ok(())
}

pub fn wrap_reasoning_envelopes_in_response(
    response: &mut UrpResponse,
    provider_type: &str,
    model: &str,
) -> io::Result<()> {
    for node in &mut response.output {
        wrap_reasoning_node_envelope(node, provider_type, model)?;
    }
    Ok(())
}

fn wrap_reasoning_envelope_in_stream_event(
    event: &mut UrpStreamEvent,
    provider_type: &str,
    model: &str,
) -> io::Result<()> {
    match event {
        UrpStreamEvent::NodeStart {
            header:
                NodeHeader::Image {
                    id: Some(id),
                    metadata,
                    ..
                },
            ..
        } => {
            wrap_reasoning_payload(
                &mut metadata.signature,
                Some(&tool_signature::image_signature_id(id)),
                provider_type,
                model,
            )?;
        }
        UrpStreamEvent::NodeStart {
            header: NodeHeader::ToolCall {
                call_id, signature, ..
            },
            ..
        } => {
            wrap_reasoning_payload(
                signature,
                Some(&tool_signature::signature_item_id(call_id)),
                provider_type,
                model,
            )?;
        }
        UrpStreamEvent::NodeStart {
            header: NodeHeader::Reasoning { id, encrypted, .. },
            ..
        } => {
            wrap_reasoning_payload(encrypted, id.as_deref(), provider_type, model)?;
        }
        UrpStreamEvent::NodeDelta {
            delta:
                NodeDelta::Reasoning {
                    encrypted,
                    metadata,
                    ..
                },
            ..
        } => {
            wrap_reasoning_payload(encrypted, metadata.item_id.as_deref(), provider_type, model)?;
        }
        UrpStreamEvent::NodeDone { node, .. } => {
            wrap_reasoning_node_envelope(node, provider_type, model)?;
        }
        UrpStreamEvent::ResponseDone { output, .. } => {
            for entry in output {
                wrap_reasoning_node_envelope(&mut entry.node, provider_type, model)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[derive(Debug, Default)]
pub struct ReasoningEnvelopeStreamState {
    pending_fragments: HashMap<u32, PendingReasoningEnvelopeFragments>,
    /// The envelopes that deltas carried, keyed by `node_index`.
    emitted: HashMap<u32, EmittedReasoningEnvelope>,
}

#[derive(Debug)]
struct EmittedReasoningEnvelope {
    payload: Value,
    wrapped: Value,
}

impl EmittedReasoningEnvelope {
    /// A snapshot with the streamed payload, or with none, takes the streamed envelope. Wrapping
    /// the payload again could change the envelope, because a snapshot can assign an item id that
    /// the delta did not have, and the terminal entry wins over earlier events (STR-8e).
    fn restore(&self, encrypted: &mut Option<Value>) {
        if encrypted
            .as_ref()
            .is_none_or(|value| *value == self.payload || !encrypted_value_is_non_empty(value))
        {
            *encrypted = Some(self.wrapped.clone());
        }
    }
}

#[derive(Debug, Default)]
struct PendingReasoningEnvelopeFragments {
    values: Vec<Value>,
    item_id: Option<String>,
    source: Option<String>,
    extra_body: HashMap<String, Value>,
}

impl PendingReasoningEnvelopeFragments {
    fn push(
        &mut self,
        value: Value,
        source: Option<&String>,
        metadata: &ReasoningMetadata,
        extra_body: &HashMap<String, Value>,
    ) {
        self.values.push(value);
        if let Some(source) = source.filter(|source| !source.is_empty()) {
            self.source = Some(source.clone());
        }
        if let Some(item_id) = &metadata.item_id {
            self.item_id = Some(item_id.clone());
        }
        self.extra_body.extend(extra_body.clone());
    }

    fn complete_value(&self) -> Option<Value> {
        if self.values.is_empty() {
            return None;
        }
        if self.values.iter().all(Value::is_string) {
            let mut complete = String::new();
            for value in &self.values {
                complete.push_str(value.as_str().expect("checked string fragment"));
            }
            return (!complete.is_empty()).then_some(Value::String(complete));
        }
        (self.values.len() == 1).then(|| self.values[0].clone())
    }
}

fn encrypted_value_is_non_empty(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
        _ => true,
    }
}

/// Whether encrypted deltas of this origin are fragments. A Chat `reasoning_details[]` entry
/// carries its complete payload.
fn stream_delta_uses_encrypted_fragments(
    provider_type: &str,
    extra_body: &HashMap<String, Value>,
) -> bool {
    match provider_type {
        "messages" => true,
        "chat_completion" => !extra_body.contains_key(CHAT_REASONING_DETAIL_EXTRA_KEY),
        _ => false,
    }
}

impl ReasoningEnvelopeStreamState {
    pub fn wrap_event(
        &mut self,
        mut event: UrpStreamEvent,
        provider_type: &str,
        model: &str,
    ) -> io::Result<Vec<UrpStreamEvent>> {
        match &mut event {
            UrpStreamEvent::NodeDelta {
                node_index,
                delta:
                    NodeDelta::Reasoning {
                        metadata,
                        content,
                        encrypted,
                        summary,
                        source,
                    },
                usage,
                extra_body,
            } => {
                let atomic = metadata.atomic_encrypted;
                if (atomic || stream_delta_uses_encrypted_fragments(provider_type, extra_body))
                    && let Some(payload) =
                        encrypted.take_if(|value| encrypted_value_is_non_empty(value))
                {
                    if atomic {
                        let item_id = metadata.item_id.as_deref();
                        let wrapped =
                            wrap_reasoning_value(payload.clone(), item_id, provider_type, model)?;
                        *encrypted = Some(wrapped.clone());
                        self.emitted
                            .insert(*node_index, EmittedReasoningEnvelope { payload, wrapped });
                        return Ok(vec![event]);
                    }
                    self.pending_fragments.entry(*node_index).or_default().push(
                        payload,
                        source.as_ref(),
                        metadata,
                        extra_body,
                    );
                    let has_text = [content, summary]
                        .into_iter()
                        .flatten()
                        .any(|text| !text.is_empty());
                    return Ok(if has_text || usage.is_some() {
                        vec![event]
                    } else {
                        Vec::new()
                    });
                }
            }
            UrpStreamEvent::NodeDone {
                node_index,
                node:
                    Node::Reasoning {
                        id,
                        encrypted,
                        source,
                        ..
                    },
                ..
            } => {
                if let Some(emitted) = self.emitted.get(node_index) {
                    emitted.restore(encrypted);
                } else if let Some(pending) = self.pending_fragments.remove(node_index)
                    && let Some(payload) = encrypted
                        .take()
                        .filter(encrypted_value_is_non_empty)
                        .or_else(|| pending.complete_value())
                {
                    let item_id = id.clone().or(pending.item_id);
                    let wrapped = wrap_reasoning_value(
                        payload.clone(),
                        item_id.as_deref(),
                        provider_type,
                        model,
                    )?;
                    *encrypted = Some(wrapped.clone());
                    let delta = UrpStreamEvent::NodeDelta {
                        node_index: *node_index,
                        delta: NodeDelta::Reasoning {
                            metadata: ReasoningMetadata {
                                item_id,
                                atomic_encrypted: true,
                                ..Default::default()
                            },
                            content: None,
                            encrypted: Some(wrapped.clone()),
                            summary: None,
                            source: source.clone().or(pending.source),
                        },
                        usage: None,
                        extra_body: pending.extra_body,
                    };
                    self.emitted
                        .insert(*node_index, EmittedReasoningEnvelope { payload, wrapped });
                    return Ok(vec![delta, event]);
                }
            }
            UrpStreamEvent::ResponseDone { output, .. } => {
                for entry in output {
                    if let Node::Reasoning { encrypted, .. } = &mut entry.node
                        && let Some(emitted) = entry.node_index.and_then(|i| self.emitted.get(&i))
                    {
                        emitted.restore(encrypted);
                    }
                }
                *self = Self::default();
            }
            UrpStreamEvent::Error { .. } => *self = Self::default(),
            _ => {}
        }
        wrap_reasoning_envelope_in_stream_event(&mut event, provider_type, model)?;
        Ok(vec![event])
    }
}

pub fn filter_and_unwrap_reasoning_envelopes_for_upstream(
    nodes: &mut Vec<Node>,
    provider_type: &str,
    model: &str,
    enforce_match: bool,
) -> io::Result<()> {
    let mut result = Ok(());
    nodes.retain_mut(|node| {
        if result.is_err() {
            return true;
        }
        match unwrap_request_node(node, provider_type, model, enforce_match) {
            Ok(keep) => keep,
            Err(error) => {
                result = Err(error);
                true
            }
        }
    });
    result
}

// Gemini replays a bound signature on its owning Part, not on the Reasoning carrier
// that held it during response wrapping. A mismatch drops only the signature.
fn unwrap_part_signatures(
    node: &mut Node,
    provider_type: &str,
    model: &str,
    enforce_match: bool,
) -> io::Result<()> {
    let unwrap_signature = |signature: &mut Option<Value>| -> io::Result<()> {
        if let Some(value) = signature
            && let Some(envelope) = parse_reasoning_envelope(value)?
        {
            let foreign = provider_type == ProviderProtocol::Gemini.as_str()
                && !has_gemini_signature_provenance(Some(&envelope), None);
            let mismatch =
                enforce_match && !reasoning_envelope_matches(&envelope, provider_type, model);
            *signature = (!foreign && !mismatch).then_some(envelope.payload);
        }
        Ok(())
    };
    match node {
        Node::Text { signature, .. } | Node::ToolCall { signature, .. } => {
            unwrap_signature(signature)
        }
        Node::Image { metadata, .. }
        | Node::Audio { metadata, .. }
        | Node::File { metadata, .. } => unwrap_signature(&mut metadata.signature),
        Node::ToolResult {
            signature, content, ..
        } => {
            unwrap_signature(signature)?;
            for part in content {
                if let ToolResultContent::Image { metadata, .. }
                | ToolResultContent::File { metadata, .. } = part
                {
                    unwrap_signature(&mut metadata.signature)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn unwrap_request_node(
    node: &mut Node,
    provider_type: &str,
    model: &str,
    enforce_match: bool,
) -> io::Result<bool> {
    let Node::Reasoning {
        id,
        encrypted,
        metadata,
        extra_body,
        content,
        summary,
        ..
    } = node
    else {
        unwrap_part_signatures(node, provider_type, model, enforce_match)?;
        return Ok(true);
    };
    extra_body.remove("encrypted_content");
    if let Some(value) = encrypted {
        let envelope = parse_reasoning_envelope(value)?;
        let item_id = id.as_deref().or(metadata.item_id.as_deref());
        if provider_type == ProviderProtocol::Gemini.as_str()
            && !has_gemini_signature_provenance(envelope.as_ref(), item_id)
        {
            *encrypted = None;
            return Ok(content.as_ref().is_some_and(|text| !text.is_empty())
                || summary.as_ref().is_some_and(|text| !text.is_empty()));
        }
        if let Some(envelope) = envelope {
            if enforce_match && !reasoning_envelope_matches(&envelope, provider_type, model) {
                return Ok(false);
            }
            if let Some(item_id) = envelope.item_id.filter(|id| !id.is_empty()) {
                // Responses accepts an omitted ID but rejects ciphertext replayed
                // under a different ID. Never guess which identity to substitute.
                if provider_type == ProviderProtocol::Responses.as_str()
                    && id.as_ref().is_some_and(|explicit| explicit != &item_id)
                {
                    *id = None;
                }
                metadata.item_id = Some(item_id);
            }
            *encrypted = Some(envelope.payload);
        }
    }
    Ok(true)
}
