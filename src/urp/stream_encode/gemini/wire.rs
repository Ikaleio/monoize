//! The Parts one Gemini stream put on the wire, and the reconciliation of later node versions
//! with them (GEM-9). An emitted Part cannot be amended, replaced, moved, or retracted; only an
//! unsigned plain text Part may grow by a suffix.

use super::nodes::live_text;
use crate::urp::decode::gemini::{PART_SIGNATURE_ID_PREFIX, is_signature_carrier, node_extra};
use crate::urp::encode::gemini::{content_extra, encode_response_node_parts};
use crate::urp::{Node, citations, is_internal_key};
use serde_json::{Map, Value, json};

/// The Parts on the wire for one node.
struct EmittedNode {
    /// Every Part emitted for the node in full form: accumulated text, not fragments.
    parts: Vec<Value>,
    /// The assembled Part that holds the node's first fragment, and the text bytes before it
    /// there. A client merges adjacent plain fragments of one kind into one Part (GEM-6, PG5b).
    first_part: (usize, u64),
    /// Answer text bytes on the wire before the node.
    answer_offset: u64,
    /// Number of citations already encoded while the node was open.
    live_citations: usize,
}

#[derive(Default)]
pub(super) struct WireState {
    /// Every node with Parts on the wire, in wire order.
    emitted: Vec<EmittedNode>,
    /// `(thought, text bytes)` of the last assembled Part while a plain fragment can extend it.
    last_fragment: Option<(bool, u64)>,
    assembled_parts: usize,
    /// When the terminal carries its own Content, segments can address Parts in that frame.
    terminal_part: Option<usize>,
    answer_bytes: u64,
    /// Every citation source, grounding chunk, and grounding support on the wire.
    sources: Vec<Value>,
    chunks: Vec<Value>,
    supports: Vec<Value>,
}

impl WireState {
    /// The number of nodes with Parts on the wire.
    pub(super) fn len(&self) -> usize {
        self.emitted.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.emitted.is_empty()
    }

    pub(super) fn begin_native_terminal(&mut self) {
        self.terminal_part = Some(0);
    }

    /// The emitted text of the node at wire `position`.
    pub(super) fn text(&self, position: usize) -> Option<&str> {
        self.emitted[position].parts.first()?.get("text")?.as_str()
    }

    /// Emits the new text and citations of an open node. `position` is the node's place on the
    /// wire, set by its first Part.
    pub(super) fn emit_live(
        &mut self,
        position: &mut Option<usize>,
        node: &Node,
        candidates: &mut Vec<Value>,
    ) -> Result<(), String> {
        let content = match position.and_then(|position| self.append_live(position, node)) {
            Some(content) => Some(content),
            None => self.reconcile(position, node)?,
        };
        candidates.extend(content.map(content_candidate));
        // Encoding a citation scans the node text, so text deltas skip the citations encoded
        // before. `emit_complete` retries ranges that ran ahead of the text.
        if let (Some(position), Node::Text { citations, .. }) = (*position, node)
            && citations.len() > self.emitted[position].live_citations
        {
            self.emitted[position].live_citations = citations.len();
            candidates.extend(self.annotate(position, node, None));
        }
        Ok(())
    }

    /// Emits what the wire lacks of a complete node.
    pub(super) fn emit_complete(
        &mut self,
        position: &mut Option<usize>,
        node: &Node,
        candidates: &mut Vec<Value>,
    ) -> Result<(), String> {
        // Reconciliation replaces the assembled text, so measure the already sent prefix first.
        let frame_position = self.terminal_part.map(|part| {
            let prefix = position.and_then(|pos| self.text(pos)).map_or(0, str::len);
            (part, prefix as u64)
        });
        let mut content = self.reconcile(position, node)?;
        // A projected Part and its carrier can be rejoined only before either is sent.
        // Keep both canonical positions for later reconciliation, but count one wire Part.
        if let Node::Reasoning { id: Some(id), .. } = node
            && id.starts_with(PART_SIGNATURE_ID_PREFIX)
            && is_signature_carrier(node)
            && let Some(signature) = content
                .as_mut()
                .and_then(|content| content.pointer_mut("/parts/0/thoughtSignature"))
            && let Some(part) = candidates
                .iter_mut()
                .rev()
                .find_map(|candidate| candidate.pointer_mut("/content/parts/0"))
            && part.get("thoughtSignature").is_none()
            && part.get("thought") != Some(&Value::Bool(true))
            && (part.get("text").is_some()
                || part.get("inlineData").is_some()
                || part.get("fileData").is_some())
        {
            part["thoughtSignature"] = signature.take();
            self.assembled_parts -= 1;
            return Ok(());
        }
        let frame_position = frame_position.filter(|_| content.is_some());
        if let (Some(next), Some(content)) = (&mut self.terminal_part, &content) {
            *next += content["parts"].as_array().map_or(0, Vec::len);
        }
        candidates.extend(content.map(content_candidate));
        if let Some(position) = *position {
            candidates.extend(self.annotate(position, node, frame_position));
        }
        Ok(())
    }

    /// Zero-`Value` fast path for extending the last emitted plain non-thought text Part.
    pub(super) fn try_append_plain_text(&mut self, position: usize, suffix: &str) -> bool {
        let Some((false, offset)) = self.last_fragment else {
            return false;
        };
        if position + 1 != self.emitted.len() {
            return false;
        }
        let [part] = self.emitted[position].parts.as_mut_slice() else {
            return false;
        };
        let Some(Value::String(emitted)) = part.get_mut("text") else {
            return false;
        };
        emitted.push_str(suffix);
        let bytes = suffix.len() as u64;
        self.answer_bytes += bytes;
        self.last_fragment = Some((false, offset + bytes));
        true
    }

    pub(super) fn live_citations(&self, position: usize) -> usize {
        self.emitted[position].live_citations
    }

    /// The content that extends the last Part by new live text. Live text only grows, so this
    /// avoids encoding and comparing the whole text for each delta. Returns `None` when the node
    /// needs `reconcile`.
    fn append_live(&mut self, position: usize, node: &Node) -> Option<Value> {
        let (thought, _) = self.last_fragment?;
        if position + 1 != self.emitted.len() {
            return None;
        }
        let [part] = self.emitted[position].parts.as_mut_slice() else {
            return None;
        };
        let Some(Value::String(emitted)) = part.get_mut("text") else {
            return None;
        };
        let suffix = live_text(node)?
            .get(emitted.len()..)
            .filter(|suffix| !suffix.is_empty())?;
        emitted.push_str(suffix);
        let mut fragment = json!({ "text": suffix });
        if thought {
            fragment["thought"] = json!(true);
        }
        self.place_fragment(&fragment, Some(thought));
        Some(model_content(Map::new(), vec![fragment]))
    }

    /// Reconciles `node` with its Parts on the wire. Returns the frame `content` that carries
    /// what the wire lacks, or `None` when the wire already holds the node.
    fn reconcile(
        &mut self,
        position: &mut Option<usize>,
        node: &Node,
    ) -> Result<Option<Value>, String> {
        let parts = node_parts(node)?;
        let fragments = match *position {
            None if parts.is_empty() => return Ok(None),
            None => parts.clone(),
            Some(position) => {
                let emitted = &self.emitted[position].parts;
                if parts.is_empty() {
                    return Err("Gemini cannot delete a Part that was already emitted".into());
                }
                if *emitted == parts {
                    return Ok(None);
                }
                if position + 1 < self.emitted.len() {
                    return Err("Gemini cannot modify a Part before a later emitted Part".into());
                }
                vec![suffix_fragment(emitted, &parts)?]
            }
        };
        let envelope: Map<String, Value> = content_extra(node)
            .into_iter()
            .filter(|(key, _)| !is_internal_key(key) && !matches!(key.as_str(), "role" | "parts"))
            .collect();
        let answer_offset = self.answer_bytes;
        let mut first_part = None;
        for fragment in &fragments {
            if first_part.is_some() {
                // Only the first Part of a frame can continue the previous frame's fragment.
                self.last_fragment = None;
            }
            // A signed owner and a Content with native members cannot extend plain text.
            let kind = plain_fragment_kind(fragment).filter(|_| {
                envelope.is_empty() && !node_extra(node).contains_key(crate::urp::GEMINI_FRAME_KEY)
            });
            let placed = self.place_fragment(fragment, kind);
            first_part.get_or_insert(placed);
        }
        match *position {
            Some(position) => self.emitted[position].parts = parts,
            None => {
                *position = Some(self.emitted.len());
                self.emitted.push(EmittedNode {
                    parts,
                    first_part: first_part.unwrap_or_default(),
                    answer_offset,
                    live_citations: 0,
                });
            }
        }
        Ok(Some(model_content(envelope, fragments)))
    }

    /// Counts one fragment. Returns the assembled Part that receives it and the text bytes that
    /// Part held before. `kind` is `plain_fragment_kind` of a fragment that may merge.
    fn place_fragment(&mut self, fragment: &Value, kind: Option<bool>) -> (usize, u64) {
        let bytes = fragment
            .get("text")
            .and_then(Value::as_str)
            .map_or(0, |text| text.len() as u64);
        if fragment.get("thought") != Some(&Value::Bool(true)) {
            self.answer_bytes += bytes;
        }
        let offset = match self.last_fragment {
            Some((last, held)) if Some(last) == kind => held,
            _ => {
                self.assembled_parts += 1;
                0
            }
        };
        self.last_fragment = kind.map(|kind| (kind, offset + bytes));
        (self.assembled_parts - 1, offset)
    }

    /// The citations of an emitted node that the wire lacks, at their wire offsets. Chunk indices
    /// address the chunks of the whole stream, so a support can cite a chunk of an earlier frame.
    fn annotate(
        &mut self,
        position: usize,
        node: &Node,
        frame_position: Option<(usize, u64)>,
    ) -> Option<Value> {
        let nodes = std::slice::from_ref(node);
        let (part, part_offset) = self.emitted[position].first_part;
        let answer_offset = self.emitted[position].answer_offset;
        let mut candidate = Map::new();

        let known_sources = self.sources.len();
        for mut source in citations::encode_gemini(nodes) {
            shift_range(&mut source, answer_offset);
            if !self.sources.contains(&source) {
                self.sources.push(source);
            }
        }
        if self.sources.len() > known_sources {
            let sources = json!({ "citationSources": self.sources[known_sources..] });
            candidate.insert("citationMetadata".into(), sources);
        }

        let (known_chunks, known_supports) = (self.chunks.len(), self.supports.len());
        if let Some(mut grounding) = citations::encode_gemini_grounding(nodes) {
            let mut stream_indices = Vec::new();
            for chunk in grounding["groundingChunks"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let known = self.chunks.iter().position(|known| known == chunk);
                stream_indices.push(known.unwrap_or(self.chunks.len()));
                if known.is_none() {
                    self.chunks.push(chunk.clone());
                }
            }
            for support in grounding["groundingSupports"]
                .as_array_mut()
                .into_iter()
                .flatten()
            {
                let segment = &mut support["segment"];
                // The decoder rebases frame-local UTF-8 offsets onto a merged text node. Undo
                // that only for ranges wholly in the fragment now being sent. Late annotations
                // of earlier text still address the assembled Part.
                if let Some((local_part, prefix)) = frame_position
                    && let Some(start) = segment["startIndex"].as_u64()
                    && let Some(end) = segment["endIndex"].as_u64()
                    && start >= prefix
                {
                    segment["partIndex"] = json!(local_part);
                    segment["startIndex"] = json!(start - prefix);
                    segment["endIndex"] = json!(end - prefix);
                } else {
                    segment["partIndex"] = json!(part);
                    shift_range(segment, part_offset);
                }
                for index in support["groundingChunkIndices"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                {
                    if let Some(local) = index.as_u64() {
                        *index = json!(stream_indices[local as usize]);
                    }
                }
                if !self.supports.contains(support) {
                    self.supports.push(support.take());
                }
            }
        }
        if self.supports.len() > known_supports {
            let mut grounding = json!({ "groundingSupports": self.supports[known_supports..] });
            if self.chunks.len() > known_chunks {
                grounding["groundingChunks"] = json!(self.chunks[known_chunks..]);
            }
            candidate.insert("groundingMetadata".into(), grounding);
        }
        (!candidate.is_empty()).then_some(Value::Object(candidate))
    }

    /// Moves the annotations of the terminal `candidate` to their wire offsets. They repeat the
    /// live annotations because SDK aggregators keep only the metadata of the last frame.
    pub(super) fn finish_annotations(&self, candidate: &mut Map<String, Value>) {
        if let Some(sources) = candidate
            .get_mut("citationMetadata")
            .and_then(|metadata| metadata.get_mut("citationSources"))
        {
            *sources = json!(self.sources);
        }
        if let Some(grounding) = candidate
            .get_mut("groundingMetadata")
            .filter(|grounding| grounding.get("groundingSupports").is_some())
        {
            grounding["groundingChunks"] = json!(self.chunks);
            grounding["groundingSupports"] = json!(self.supports);
        }
    }
}

/// The Parts of a node that put anything on the wire. An empty plain fragment adds nothing to
/// the answer a client assembles, so a node that holds only one can still disappear.
pub(super) fn node_parts(node: &Node) -> Result<Vec<Value>, String> {
    let mut parts = encode_response_node_parts(node)?;
    parts.retain(|part| plain_fragment_kind(part).is_none() || part["text"] != "");
    Ok(parts)
}

fn content_candidate(content: Value) -> Value {
    Value::Object(Map::from_iter([("content".to_string(), content)]))
}

/// A model Content with the native members of `envelope`.
fn model_content(mut envelope: Map<String, Value>, parts: Vec<Value>) -> Value {
    envelope.insert("role".into(), json!("model"));
    envelope.insert("parts".into(), Value::Array(parts));
    Value::Object(envelope)
}

/// Moves a byte range behind `offset` bytes of earlier text.
fn shift_range(range: &mut Value, offset: u64) {
    for key in ["startIndex", "endIndex"] {
        if let Some(index) = range.get(key).and_then(Value::as_u64) {
            range[key] = json!(index + offset);
        }
    }
}

/// The fragment that extends an emitted unsigned text Part to `parts`: the same Part shape with
/// only the new text suffix. A late signature travels on the suffix Part.
fn suffix_fragment(emitted: &[Value], parts: &[Value]) -> Result<Value, String> {
    let ([old], [new]) = (emitted, parts) else {
        return Err("Gemini cannot replace Parts that were already emitted".into());
    };
    let old_signed = old.get("thoughtSignature").is_some();
    let shape = |part: &Value| {
        let mut shape = part.clone();
        if let Some(obj) = shape.as_object_mut() {
            obj.remove("text");
            obj.remove("thoughtSignature");
        }
        shape
    };
    match (
        old.get("text").and_then(Value::as_str),
        new.get("text").and_then(Value::as_str),
    ) {
        (Some(prefix), Some(text))
            if !old_signed && text.starts_with(prefix) && shape(old) == shape(new) =>
        {
            let mut fragment = new.clone();
            fragment["text"] = json!(&text[prefix.len()..]);
            Ok(fragment)
        }
        _ => Err("Gemini cannot replace a Part that was already emitted".into()),
    }
}

/// `Some(thought)` for a Part that holds only text (and the thought flag): a fragment a client
/// appends to an adjacent fragment of the same kind.
pub(super) fn plain_fragment_kind(part: &Value) -> Option<bool> {
    let part = part.as_object()?;
    part.get("text")?.as_str()?;
    let thought = part.get("thought").and_then(Value::as_bool) == Some(true);
    part.keys()
        .all(|key| key == "text" || (thought && key == "thought"))
        .then_some(thought)
}
