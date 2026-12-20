use crate::urp::citations::{Citation, TextSpan, rebase_citation};
use crate::urp::{
    ImageSource, Node, NodeDelta, NodeHeader, OrdinaryRole, TerminalNode, UrpResponse,
    UrpStreamEvent,
};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Default)]
struct StreamTextNodeState {
    header_id: Option<String>,
    header_phase: Option<String>,
    header_extra_body: HashMap<String, Value>,
    buffered_tail: String,
    cleaned_content: String,
    start_emitted: bool,
    saw_delta: bool,
    /// Source characters consumed so far, including removed image markdown (AMIO-13).
    source_chars: u64,
    spans: Vec<TextSpan>,
    citations: Vec<Citation>,
    pending_citations: Vec<Citation>,
    seen_citations: usize,
    /// Indices of the image nodes emitted from this text node, in emission order.
    image_indices: Vec<u32>,
}

/// What the stream announced for one completed source text node.
struct DoneTextNode {
    /// Kept runs, for late citations.
    spans: Vec<TextSpan>,
    text_announced: bool,
    image_indices: Vec<u32>,
}

pub(super) struct StreamState {
    node_text_parts: HashMap<u32, StreamTextNodeState>,
    done_nodes: HashMap<u32, DoneTextNode>,
    next_synthetic_node_index: u32,
}

impl Default for StreamState {
    fn default() -> Self {
        Self {
            node_text_parts: HashMap::new(),
            done_nodes: HashMap::new(),
            next_synthetic_node_index: u32::MAX,
        }
    }
}

impl StreamState {
    /// Whether the source text node `node_index` was announced downstream, and the indices of
    /// the image nodes emitted from it.
    fn streamed_text(&self, node_index: u32) -> Option<(bool, &[u32])> {
        if let Some(done) = self.done_nodes.get(&node_index) {
            return Some((done.text_announced, &done.image_indices));
        }
        self.node_text_parts
            .get(&node_index)
            .map(|node| (node.start_emitted, node.image_indices.as_slice()))
    }
}

pub(super) fn apply_response(resp: &mut UrpResponse) {
    let mut rewritten = Vec::with_capacity(resp.output.len());
    for node in resp.output.drain(..) {
        match split_assistant_markdown_images(node) {
            MarkdownImageSplit::Split(text, images) => {
                rewritten.extend(text.into_iter().chain(images))
            }
            MarkdownImageSplit::Unchanged(node) => rewritten.push(node),
        }
    }
    resp.output = rewritten;
}

enum MarkdownImageSplit {
    Unchanged(Node),
    Split(Option<Node>, Vec<Node>),
}

/// Splits an assistant text node into its cleaned text (absent when empty) and image nodes.
/// Returns other nodes unchanged.
fn split_assistant_markdown_images(node: Node) -> MarkdownImageSplit {
    let Node::Text {
        logprobs: _,
        signature: _,
        mut citations,
        id,
        role: OrdinaryRole::Assistant,
        content,
        phase,
        extra_body,
        cache_breakpoint,
    } = node
    else {
        return MarkdownImageSplit::Unchanged(node);
    };
    let (cleaned, images, spans) = extract_markdown_images_from_text(&content);
    let text = (!cleaned.is_empty()).then(|| {
        for citation in &mut citations {
            rebase_citation(citation, &spans);
        }
        Node::Text {
            logprobs: None,
            signature: None,
            citations,
            id,
            role: OrdinaryRole::Assistant,
            content: cleaned,
            phase,
            extra_body,
            cache_breakpoint,
        }
    });
    let images = images.into_iter().map(assistant_image_node).collect();
    MarkdownImageSplit::Split(text, images)
}

fn assistant_image_node(source: ImageSource) -> Node {
    Node::Image {
        metadata: Default::default(),
        id: None,
        role: OrdinaryRole::Assistant,
        source,
        extra_body: HashMap::new(),
    }
}

/// STR-8c: a split text entry keeps the index the stream announced for its kept text, and each
/// image entry takes the index of the image node streamed at the same position. Parts the stream
/// never announced are unannounced.
fn rewrite_terminal_output(output: &mut Vec<TerminalNode>, state: &StreamState) {
    let mut rewritten = Vec::with_capacity(output.len());
    for TerminalNode { node_index, node } in output.drain(..) {
        let (text, images) = match split_assistant_markdown_images(node) {
            MarkdownImageSplit::Split(text, images) => (text, images),
            MarkdownImageSplit::Unchanged(node) => {
                rewritten.push(TerminalNode { node_index, node });
                continue;
            }
        };
        let (text_index, image_indices) = match node_index
            .and_then(|index| state.streamed_text(index).map(|streamed| (index, streamed)))
        {
            Some((index, (text_announced, image_indices))) => {
                (text_announced.then_some(index), image_indices)
            }
            None => (None, &[][..]),
        };
        if let Some(node) = text {
            rewritten.push(TerminalNode {
                node_index: text_index,
                node,
            });
        }
        let mut image_indices = image_indices.iter().copied();
        rewritten.extend(images.into_iter().map(|node| TerminalNode {
            node_index: image_indices.next(),
            node,
        }));
    }
    *output = rewritten;
}

fn extract_markdown_images_from_text(content: &str) -> (String, Vec<ImageSource>, Vec<TextSpan>) {
    let (segments, tail) = split_stream_segments(content, true, |_| true);
    debug_assert!(tail.is_empty());
    let mut images = Vec::new();
    let mut cleaned = String::new();
    let mut spans = Vec::new();
    for segment in segments {
        match segment {
            StreamSegment::Text {
                content: text,
                source_start,
            } => {
                spans.push(kept_span(content, 0, source_start, &text, &spans));
                cleaned.push_str(&text);
            }
            StreamSegment::Image(source) => images.push(source),
        }
    }
    (cleaned, images, spans)
}

/// The run `text`, found at byte `source_start` of `source`, whose first character has character
/// position `source_base` plus its position in `source`.
fn kept_span(
    source: &str,
    source_base: u64,
    source_start: usize,
    text: &str,
    spans: &[TextSpan],
) -> TextSpan {
    let start = source_base + source[..source_start].chars().count() as u64;
    TextSpan {
        group: 0,
        source_start: start,
        source_end: start + text.chars().count() as u64,
        out_start: spans.last().map_or(0, |last| {
            last.out_start + (last.source_end - last.source_start)
        }),
    }
}

#[derive(Debug)]
pub(in crate::urp) enum StreamSegment {
    Text {
        content: String,
        source_start: usize,
    },
    Image(ImageSource),
}

enum CandidateParse {
    Valid { end: usize, source: ImageSource },
    Invalid { safe_end: usize },
    Incomplete,
}

pub(in crate::urp) fn split_stream_segments(
    content: &str,
    terminal: bool,
    allow_url: fn(&str) -> bool,
) -> (Vec<StreamSegment>, String) {
    let bytes = content.as_bytes();
    let mut i = 0usize;
    let mut text = String::new();
    let mut text_start = 0usize;
    let mut segments = Vec::new();

    while i < bytes.len() {
        if !terminal && bytes[i] == b'!' && i + 1 == bytes.len() {
            break;
        }
        if bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[') {
            match parse_markdown_candidate(content, i, allow_url) {
                CandidateParse::Valid { end, source } => {
                    if !text.is_empty() {
                        segments.push(StreamSegment::Text {
                            content: std::mem::take(&mut text),
                            source_start: text_start,
                        });
                    }
                    segments.push(StreamSegment::Image(source));
                    i = end;
                    continue;
                }
                CandidateParse::Invalid { safe_end } => {
                    if text.is_empty() {
                        text_start = i;
                    }
                    text.push_str(&content[i..safe_end]);
                    i = safe_end;
                    continue;
                }
                CandidateParse::Incomplete => break,
            }
        }

        let ch = content[i..].chars().next().expect("stream parser char");
        if text.is_empty() {
            text_start = i;
        }
        text.push(ch);
        i += ch.len_utf8();
    }

    let mut tail = if i < bytes.len() {
        content[i..].to_string()
    } else {
        String::new()
    };
    if terminal && !tail.is_empty() {
        if text.is_empty() {
            text_start = i;
        }
        text.push_str(&tail);
        tail.clear();
    }
    if !text.is_empty() {
        segments.push(StreamSegment::Text {
            content: text,
            source_start: text_start,
        });
    }
    (segments, tail)
}

fn parse_markdown_candidate(
    content: &str,
    start: usize,
    allow_url: fn(&str) -> bool,
) -> CandidateParse {
    let bytes = content.as_bytes();
    let mut close_bracket = start + 2;
    while close_bracket < bytes.len() && bytes[close_bracket] != b']' {
        close_bracket += 1;
    }
    if close_bracket >= bytes.len() {
        return CandidateParse::Incomplete;
    }
    let after_bracket = close_bracket + 1;
    if after_bracket >= bytes.len() {
        return CandidateParse::Incomplete;
    }
    if bytes[after_bracket] != b'(' {
        return CandidateParse::Invalid {
            safe_end: after_bracket,
        };
    }

    let url_start = after_bracket + 1;
    if url_start >= bytes.len() {
        return CandidateParse::Incomplete;
    }

    let mut i = url_start;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b')' {
            if i == url_start {
                return CandidateParse::Invalid { safe_end: i + 1 };
            }
            let url = &content[url_start..i];
            return match parse_markdown_image_source(url, allow_url) {
                Some(source) => CandidateParse::Valid { end: i + 1, source },
                None => CandidateParse::Invalid { safe_end: i + 1 },
            };
        }
        if byte.is_ascii_whitespace() {
            return CandidateParse::Invalid { safe_end: i + 1 };
        }
        i += 1;
    }
    CandidateParse::Incomplete
}

impl StreamState {
    pub(super) fn normalize_event(
        &mut self,
        event: UrpStreamEvent,
        emitted: &mut Vec<UrpStreamEvent>,
    ) {
        let start = emitted.len();
        match event {
            UrpStreamEvent::NodeStart {
                node_index,
                header:
                    NodeHeader::Text {
                        id,
                        role: OrdinaryRole::Assistant,
                        phase,
                        ..
                    },
                extra_body,
            } => {
                self.node_text_parts.insert(
                    node_index,
                    StreamTextNodeState {
                        header_id: id,
                        header_phase: phase,
                        header_extra_body: extra_body,
                        ..Default::default()
                    },
                );
            }
            UrpStreamEvent::NodeDelta {
                node_index,
                delta:
                    NodeDelta::Text {
                        content,
                        mut citations,
                        ..
                    },
                usage,
                extra_body,
            } if self.node_text_parts.contains_key(&node_index) => {
                let mut part = self
                    .node_text_parts
                    .remove(&node_index)
                    .expect("text node state");
                part.saw_delta = true;
                let combined = if part.buffered_tail.is_empty() {
                    content
                } else {
                    part.buffered_tail.push_str(&content);
                    std::mem::take(&mut part.buffered_tail)
                };
                let (segments, tail) = split_stream_segments(&combined, false, |_| true);
                part.buffered_tail = tail;
                emit_node_segments(
                    node_index,
                    self,
                    &mut part,
                    &combined,
                    segments,
                    emitted,
                    &extra_body,
                );
                part.seen_citations += citations.len();
                part.pending_citations.append(&mut citations);
                place_citations(node_index, &mut part, false, emitted);
                attach_usage_to_last_node_event(&mut emitted[start..], usage);
                self.node_text_parts.insert(node_index, part);
            }
            UrpStreamEvent::NodeDone {
                node_index,
                node:
                    Node::Text {
                        citations,
                        id,
                        role: OrdinaryRole::Assistant,
                        content,
                        phase,
                        extra_body,
                        ..
                    },
                usage,
                extra_body: event_extra_body,
            } => {
                let mut part = self.node_text_parts.remove(&node_index).unwrap_or_else(|| {
                    StreamTextNodeState {
                        header_id: id.clone(),
                        header_phase: phase.clone(),
                        ..Default::default()
                    }
                });
                if !part.saw_delta {
                    part.buffered_tail = content;
                }
                self.finish_text(node_index, &mut part, citations, emitted);
                if part.start_emitted {
                    emitted.push(UrpStreamEvent::NodeDone {
                        node_index,
                        node: Node::Text {
                            logprobs: None,
                            signature: None,
                            citations: part.citations,
                            id,
                            role: OrdinaryRole::Assistant,
                            content: part.cleaned_content,
                            phase,
                            extra_body,
                            cache_breakpoint: None,
                        },
                        usage: None,
                        extra_body: event_extra_body,
                    });
                }
                attach_usage_to_last_node_event(&mut emitted[start..], usage);
            }
            mut event => {
                self.rewrite_control_or_terminal(&mut event);
                emitted.push(event);
            }
        }
    }

    fn finish_text(
        &mut self,
        node_index: u32,
        part: &mut StreamTextNodeState,
        citations: Vec<Citation>,
        emitted: &mut Vec<UrpStreamEvent>,
    ) {
        let source = std::mem::take(&mut part.buffered_tail);
        let (segments, tail) = split_stream_segments(&source, true, |_| true);
        part.buffered_tail = tail;
        emit_node_segments(
            node_index,
            self,
            part,
            &source,
            segments,
            emitted,
            &HashMap::new(),
        );
        part.pending_citations
            .extend(citations.into_iter().skip(part.seen_citations));
        place_citations(node_index, part, true, emitted);
        self.done_nodes.insert(
            node_index,
            DoneTextNode {
                spans: std::mem::take(&mut part.spans),
                text_announced: part.start_emitted,
                image_indices: std::mem::take(&mut part.image_indices),
            },
        );
    }

    fn rewrite_control_or_terminal(&mut self, event: &mut UrpStreamEvent) {
        match event {
            UrpStreamEvent::ProviderControl {
                event_name, data, ..
            } => {
                // AMIO-13: late citations of a completed node follow its kept text.
                if let Some((node_index, mut citations)) =
                    crate::urp::citations::parse_chat_annotations_control(event_name, data)
                    && let Some(done) = self.done_nodes.get(&node_index)
                {
                    for citation in &mut citations {
                        rebase_citation(citation, &done.spans);
                    }
                    *event =
                        crate::urp::citations::chat_annotations_control(node_index, &citations);
                }
            }
            UrpStreamEvent::ResponseDone { output, .. } => {
                rewrite_terminal_output(output, self);
                self.node_text_parts.clear();
            }
            _ => {}
        }
    }
}

fn allocate_synthetic_node_index(state: &mut StreamState) -> u32 {
    let node_index = state.next_synthetic_node_index;
    state.next_synthetic_node_index = state.next_synthetic_node_index.saturating_sub(1);
    node_index
}

fn ensure_text_node_start(
    node_index: u32,
    node_state: &mut StreamTextNodeState,
    emitted: &mut Vec<UrpStreamEvent>,
) {
    if node_state.start_emitted {
        return;
    }
    emitted.push(UrpStreamEvent::NodeStart {
        node_index,
        header: NodeHeader::Text {
            signature: None,
            citations: Vec::new(),
            id: node_state.header_id.take(),
            role: OrdinaryRole::Assistant,
            phase: node_state.header_phase.take(),
        },
        extra_body: std::mem::take(&mut node_state.header_extra_body),
    });
    node_state.start_emitted = true;
}

fn emit_synthetic_image_node(
    state: &mut StreamState,
    node_state: &mut StreamTextNodeState,
    source: ImageSource,
    emitted: &mut Vec<UrpStreamEvent>,
) {
    let node_index = allocate_synthetic_node_index(state);
    node_state.image_indices.push(node_index);
    emitted.push(UrpStreamEvent::NodeStart {
        node_index,
        header: NodeHeader::Image {
            metadata: Default::default(),
            id: None,
            role: OrdinaryRole::Assistant,
        },
        extra_body: HashMap::new(),
    });
    emitted.push(UrpStreamEvent::NodeDone {
        node_index,
        node: assistant_image_node(source),
        usage: None,
        extra_body: HashMap::new(),
    });
}

fn emit_node_segments(
    node_index: u32,
    state: &mut StreamState,
    node_state: &mut StreamTextNodeState,
    source: &str,
    segments: Vec<StreamSegment>,
    emitted: &mut Vec<UrpStreamEvent>,
    delta_extra_body: &HashMap<String, Value>,
) {
    let source_base = node_state.source_chars;
    node_state.source_chars +=
        (source.chars().count() - node_state.buffered_tail.chars().count()) as u64;
    for segment in segments {
        match segment {
            StreamSegment::Text {
                content: text,
                source_start,
            } => {
                if text.is_empty() {
                    continue;
                }
                ensure_text_node_start(node_index, node_state, emitted);
                let span = kept_span(source, source_base, source_start, &text, &node_state.spans);
                node_state.spans.push(span);
                node_state.cleaned_content.push_str(&text);
                emitted.push(UrpStreamEvent::NodeDelta {
                    node_index,
                    delta: NodeDelta::Text {
                        logprobs: None,
                        signature: None,
                        citations: Vec::new(),
                        content: text,
                    },
                    usage: None,
                    extra_body: delta_extra_body.clone(),
                });
            }
            StreamSegment::Image(source) => {
                emit_synthetic_image_node(state, node_state, source, emitted)
            }
        }
    }
}

/// AMIO-13: moves citations whose range was parsed into cleaned-text coordinates.
fn place_citations(
    node_index: u32,
    node_state: &mut StreamTextNodeState,
    terminal: bool,
    emitted: &mut Vec<UrpStreamEvent>,
) {
    for mut citation in std::mem::take(&mut node_state.pending_citations) {
        let ready = terminal
            || (node_state.start_emitted
                && citation
                    .answer_range
                    .as_ref()
                    .is_none_or(|range| range.start < node_state.source_chars));
        if !ready {
            node_state.pending_citations.push(citation);
            continue;
        }
        // No text remains to cite.
        if !node_state.start_emitted || rebase_citation(&mut citation, &node_state.spans).is_none()
        {
            continue;
        }
        node_state.citations.push(citation.clone());
        emitted.push(UrpStreamEvent::NodeDelta {
            node_index,
            delta: NodeDelta::Text {
                logprobs: None,
                signature: None,
                citations: vec![citation],
                content: String::new(),
            },
            usage: None,
            extra_body: HashMap::new(),
        });
    }
}

fn attach_usage_to_last_node_event(
    events: &mut [UrpStreamEvent],
    usage: Option<crate::urp::Usage>,
) {
    let Some(usage) = usage else {
        return;
    };
    let Some(last) = events.last_mut() else {
        return;
    };
    match last {
        UrpStreamEvent::NodeDelta { usage: slot, .. }
        | UrpStreamEvent::NodeDone { usage: slot, .. }
        | UrpStreamEvent::ResponseDone { usage: slot, .. } => *slot = Some(usage),
        _ => {}
    }
}

fn parse_markdown_image_source(url: &str, allow_url: fn(&str) -> bool) -> Option<ImageSource> {
    if let Some(rest) = url.strip_prefix("data:") {
        let (meta, data) = rest.split_once(',')?;
        if !meta.ends_with(";base64") {
            return None;
        }
        let media_type = meta.trim_end_matches(";base64");
        if !media_type.starts_with("image/") || data.is_empty() {
            return None;
        }
        return Some(ImageSource::Base64 {
            media_type: media_type.to_string(),
            data: data.to_string(),
        });
    }
    allow_url(url).then(|| ImageSource::Url {
        url: url.to_string(),
        detail: None,
    })
}
