use crate::urp::citations::{Citation, TextSpan, rebase_citation};
use crate::urp::{
    Node, NodeDelta, NodeHeader, OrdinaryRole, TerminalNode, UrpResponse, UrpStreamEvent,
};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Text,
    Reasoning,
}

struct OpenSegment {
    out_index: u32,
    mode: Mode,
    content: String,
    source_start: u64,
    citations: Vec<Citation>,
}

struct TextSplit {
    phase: Option<String>,
    id: Option<String>,
    mode: Mode,
    buffer: String,
    open: Option<OpenSegment>,
    /// Source characters consumed so far, including tags (TXI-6).
    source_pos: u64,
    /// Kept runs of the closed text segments.
    spans: Vec<TextSpan>,
    /// Citations whose range is not segmented yet.
    pending: Vec<Citation>,
    /// Citations already received through deltas.
    seen_citations: usize,
}

/// TXI-3..TXI-5 state: per-text-node split state plus dense output index assignment.
#[derive(Default)]
pub(super) struct DecodeState {
    open_tag: String,
    close_tag: String,
    next_index: u32,
    index_map: HashMap<u32, u32>,
    text_nodes: HashMap<u32, TextSplit>,
    split_done: HashMap<u32, Vec<(u32, Node)>>,
}

pub(super) fn apply_response(resp: &mut UrpResponse, tag: &str) {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::with_capacity(resp.output.len());
    for node in resp.output.drain(..) {
        match node {
            Node::Text {
                role: OrdinaryRole::Assistant,
                content,
                phase,
                citations,
                ..
            } => {
                out.extend(extract_text_and_reasoning(
                    &content, phase, citations, &open, &close,
                ));
            }
            other => out.push(other),
        }
    }
    resp.output = out;
}

pub(in crate::urp) fn extract_text_and_reasoning(
    content: &str,
    phase: Option<String>,
    source_citations: Vec<Citation>,
    open: &str,
    close: &str,
) -> Vec<Node> {
    let chars = |text: &str| text.chars().count() as u64;
    let mut nodes = Vec::new();
    let mut spans = Vec::new();
    let mut rest = content;
    let mut source_pos = 0u64;
    let mut push_text = |nodes: &mut Vec<Node>, text: &str, source_pos: u64| {
        if !text.is_empty() {
            spans.push(TextSpan {
                group: nodes.len() as u32,
                source_start: source_pos,
                source_end: source_pos + chars(text),
                out_start: 0,
            });
            nodes.push(text_node(text.to_string(), phase.clone(), None));
        }
    };

    loop {
        let Some(start) = rest.find(open) else {
            push_text(&mut nodes, rest, source_pos);
            break;
        };
        let before = &rest[..start];
        push_text(&mut nodes, before, source_pos);
        source_pos += chars(before) + chars(open);
        let after_open = &rest[start + open.len()..];
        let Some(end) = after_open.find(close) else {
            if !after_open.is_empty() {
                nodes.push(reasoning_node(after_open.to_string()));
            }
            break;
        };
        let reasoning = &after_open[..end];
        if !reasoning.is_empty() {
            nodes.push(reasoning_node(reasoning.to_string()));
        }
        source_pos += chars(reasoning) + chars(close);
        rest = &after_open[end + close.len()..];
    }
    for mut citation in source_citations {
        if let Some(group) = rebase_citation(&mut citation, &spans)
            && let Some(Node::Text { citations, .. }) = nodes.get_mut(group as usize)
        {
            citations.push(citation);
        }
    }
    nodes
}

fn text_node(content: String, phase: Option<String>, id: Option<String>) -> Node {
    Node::Text {
        logprobs: None,
        signature: None,
        citations: Vec::new(),
        id,
        role: OrdinaryRole::Assistant,
        content,
        phase,
        extra_body: HashMap::new(),
        cache_breakpoint: None,
    }
}

fn reasoning_node(content: String) -> Node {
    Node::Reasoning {
        metadata: Default::default(),
        id: None,
        content: Some(content),
        encrypted: None,
        summary: None,
        source: None,
        extra_body: HashMap::new(),
    }
}

/// Bytes at the end of `buffer` that may begin `tag` once more text arrives.
fn held_tag_prefix_len(buffer: &str, tag: &str) -> usize {
    (1..tag.len())
        .rev()
        .find(|&len| tag.is_char_boundary(len) && buffer.ends_with(&tag[..len]))
        .unwrap_or(0)
}

impl DecodeState {
    pub(super) fn new(tag: &str) -> Self {
        Self {
            open_tag: format!("<{tag}>"),
            close_tag: format!("</{tag}>"),
            ..Default::default()
        }
    }

    fn allocate(&mut self) -> u32 {
        let index = self.next_index;
        self.next_index += 1;
        index
    }

    fn close_segment(&mut self, source: u32, out: &mut Vec<UrpStreamEvent>) {
        let Some(split) = self.text_nodes.get_mut(&source) else {
            return;
        };
        let Some(segment) = split.open.take() else {
            return;
        };
        let node = match segment.mode {
            Mode::Text => {
                split.spans.push(TextSpan {
                    group: segment.out_index,
                    source_start: segment.source_start,
                    source_end: split.source_pos,
                    out_start: 0,
                });
                let id = split.id.take();
                let mut node = text_node(segment.content, split.phase.clone(), id);
                if let Node::Text { citations, .. } = &mut node {
                    *citations = segment.citations;
                }
                node
            }
            Mode::Reasoning => reasoning_node(segment.content),
        };
        self.split_done
            .entry(source)
            .or_default()
            .push((segment.out_index, node.clone()));
        out.push(UrpStreamEvent::NodeDone {
            node_index: segment.out_index,
            node,
            usage: None,
            extra_body: HashMap::new(),
        });
    }

    fn emit_segment(&mut self, source: u32, text: &str, out: &mut Vec<UrpStreamEvent>) {
        if text.is_empty() {
            return;
        }
        let mode = self.text_nodes[&source].mode;
        if self.text_nodes[&source].open.is_none() {
            let out_index = self.allocate();
            let split = self.text_nodes.get_mut(&source).expect("text split state");
            let header = match mode {
                Mode::Text => NodeHeader::Text {
                    signature: None,
                    citations: Vec::new(),
                    id: split.id.clone(),
                    role: OrdinaryRole::Assistant,
                    phase: split.phase.clone(),
                },
                Mode::Reasoning => NodeHeader::reasoning(None),
            };
            split.open = Some(OpenSegment {
                out_index,
                mode,
                content: String::new(),
                source_start: split.source_pos,
                citations: Vec::new(),
            });
            out.push(UrpStreamEvent::NodeStart {
                node_index: out_index,
                header,
                extra_body: HashMap::new(),
            });
        }
        let split = self.text_nodes.get_mut(&source).expect("text split state");
        split.source_pos += text.chars().count() as u64;
        let segment = split.open.as_mut().expect("open segment");
        segment.content.push_str(text);
        let delta = match mode {
            Mode::Text => NodeDelta::Text {
                logprobs: None,
                signature: None,
                citations: Vec::new(),
                content: text.to_string(),
            },
            Mode::Reasoning => NodeDelta::Reasoning {
                metadata: Default::default(),
                content: Some(text.to_string()),
                encrypted: None,
                summary: None,
                source: None,
            },
        };
        out.push(UrpStreamEvent::NodeDelta {
            node_index: segment.out_index,
            delta,
            usage: None,
            extra_body: HashMap::new(),
        });
    }

    /// Emits every buffered byte that cannot start the awaited tag (TXI-3).
    fn drain(&mut self, source: u32, terminal: bool, out: &mut Vec<UrpStreamEvent>) {
        let split = self.text_nodes.get_mut(&source).expect("text split state");
        let mut buffer = std::mem::take(&mut split.buffer);
        let mut rest = buffer.as_str();
        loop {
            let tag = match self.text_nodes[&source].mode {
                Mode::Text => self.open_tag.as_str(),
                Mode::Reasoning => self.close_tag.as_str(),
            };
            if let Some((before, after)) = rest.split_once(tag) {
                let tag_chars = tag.chars().count() as u64;
                self.emit_segment(source, before, out);
                self.close_segment(source, out);
                let split = self.text_nodes.get_mut(&source).expect("text split state");
                split.source_pos += tag_chars;
                split.mode = match split.mode {
                    Mode::Text => Mode::Reasoning,
                    Mode::Reasoning => Mode::Text,
                };
                rest = after;
                continue;
            }
            let held = if terminal {
                0
            } else {
                held_tag_prefix_len(rest, tag)
            };
            self.emit_segment(source, &rest[..rest.len() - held], out);
            buffer.drain(..buffer.len() - held);
            self.text_nodes
                .get_mut(&source)
                .expect("text split state")
                .buffer = buffer;
            break;
        }
        if terminal {
            self.close_segment(source, out);
        }
    }

    /// TXI-6: moves held citations to their segments. A citation of a completed segment joins
    /// that segment's terminal node and goes to Chat downstreams as a control event.
    fn place_citations(&mut self, source: u32, terminal: bool, out: &mut Vec<UrpStreamEvent>) {
        let Some(split) = self.text_nodes.get_mut(&source) else {
            return;
        };
        if split.pending.is_empty() {
            return;
        }
        let mut spans = split.spans.clone();
        if let Some(open) = split.open.as_ref().filter(|open| open.mode == Mode::Text) {
            spans.push(TextSpan {
                group: open.out_index,
                source_start: open.source_start,
                source_end: split.source_pos,
                out_start: 0,
            });
        }
        for mut citation in std::mem::take(&mut split.pending) {
            let ready = terminal
                || match &citation.answer_range {
                    Some(range) => spans.iter().any(|span| span.source_end > range.start),
                    None => !spans.is_empty(),
                };
            if !ready {
                split.pending.push(citation);
                continue;
            }
            // No text segment remains to cite.
            let Some(group) = rebase_citation(&mut citation, &spans) else {
                continue;
            };
            if let Some(open) = split
                .open
                .as_mut()
                .filter(|open| open.mode == Mode::Text && open.out_index == group)
            {
                open.citations.push(citation.clone());
                out.push(UrpStreamEvent::NodeDelta {
                    node_index: group,
                    delta: NodeDelta::Text {
                        logprobs: None,
                        signature: None,
                        citations: vec![citation],
                        content: String::new(),
                    },
                    usage: None,
                    extra_body: HashMap::new(),
                });
                continue;
            }
            if let Some((_, Node::Text { citations, .. })) = self
                .split_done
                .get_mut(&source)
                .and_then(|segments| segments.iter_mut().find(|(index, _)| *index == group))
            {
                citations.push(citation.clone());
            }
            out.push(crate::urp::citations::chat_annotations_control(
                group,
                &[citation],
            ));
        }
    }

    /// STR-8c: a split text entry expands into the segments streamed for it, and every other
    /// streamed entry takes its remapped index. Streamed entries keep output-index order and
    /// precede the entries the stream never announced, which are split here.
    fn convert_terminal_output(&mut self, output: Vec<TerminalNode>) -> Vec<TerminalNode> {
        let mut streamed: Vec<(u32, TerminalNode)> = Vec::with_capacity(output.len());
        let mut unannounced = Vec::new();
        for TerminalNode { node_index, node } in output {
            if let Some(source) = node_index {
                if self.text_nodes.remove(&source).is_some() {
                    // A streamed text node that produced only empty segments has no entry.
                    let segments = self.split_done.remove(&source).unwrap_or_default();
                    streamed.extend(
                        segments
                            .into_iter()
                            .map(|(out, node)| (out, TerminalNode::streamed(out, node))),
                    );
                    continue;
                }
                if let Some(out) = self.index_map.remove(&source) {
                    streamed.push((out, TerminalNode::streamed(out, node)));
                    continue;
                }
            }
            match node {
                Node::Text {
                    role: OrdinaryRole::Assistant,
                    content,
                    phase,
                    citations,
                    ..
                } => unannounced.extend(
                    extract_text_and_reasoning(
                        &content,
                        phase,
                        citations,
                        &self.open_tag,
                        &self.close_tag,
                    )
                    .into_iter()
                    .map(TerminalNode::unannounced),
                ),
                other => unannounced.push(TerminalNode::unannounced(other)),
            }
        }
        streamed.sort_by_key(|(out, _)| *out);
        streamed
            .into_iter()
            .map(|(_, entry)| entry)
            .chain(unannounced)
            .collect()
    }

    fn remap(&self, node_index: &mut u32) {
        if let Some(out) = self.index_map.get(node_index) {
            *node_index = *out;
        }
    }

    pub(super) fn normalize_event(&mut self, mut event: UrpStreamEvent) -> Vec<UrpStreamEvent> {
        match &mut event {
            UrpStreamEvent::NodeStart {
                node_index,
                header:
                    NodeHeader::Text {
                        role: OrdinaryRole::Assistant,
                        id,
                        phase,
                        ..
                    },
                ..
            } => {
                self.text_nodes.insert(
                    *node_index,
                    TextSplit {
                        phase: phase.take(),
                        id: id.take(),
                        mode: Mode::Text,
                        buffer: String::new(),
                        open: None,
                        source_pos: 0,
                        spans: Vec::new(),
                        pending: Vec::new(),
                        seen_citations: 0,
                    },
                );
                return Vec::new();
            }
            UrpStreamEvent::NodeStart { node_index, .. } => {
                let out = self.allocate();
                self.index_map.insert(*node_index, out);
                *node_index = out;
            }
            UrpStreamEvent::NodeDelta {
                node_index, delta, ..
            } if self.text_nodes.contains_key(node_index) => {
                let source = *node_index;
                let mut out = Vec::new();
                if let NodeDelta::Text {
                    content, citations, ..
                } = delta
                {
                    let split = self.text_nodes.get_mut(&source).expect("text split state");
                    split.buffer.push_str(content);
                    split.seen_citations += citations.len();
                    split.pending.append(citations);
                    self.drain(source, false, &mut out);
                    self.place_citations(source, false, &mut out);
                }
                return out;
            }
            UrpStreamEvent::NodeDone {
                node_index, node, ..
            } if self.text_nodes.contains_key(node_index) => {
                let source = *node_index;
                let split = self.text_nodes.get_mut(&source).expect("text split state");
                if let Node::Text { citations, .. } = node {
                    let seen = split.seen_citations.min(citations.len());
                    split.pending.extend(citations.drain(seen..));
                }
                let mut out = Vec::new();
                self.place_citations(source, false, &mut out);
                self.drain(source, true, &mut out);
                self.place_citations(source, true, &mut out);
                return out;
            }
            UrpStreamEvent::NodeDelta { node_index, .. }
            | UrpStreamEvent::NodeDone { node_index, .. } => self.remap(node_index),
            UrpStreamEvent::ProviderControl {
                event_name, data, ..
            } => {
                if let Some((source, citations)) =
                    crate::urp::citations::parse_chat_annotations_control(event_name, data)
                {
                    if let Some(split) = self.text_nodes.get_mut(&source) {
                        split.pending.extend(citations);
                        let mut out = Vec::new();
                        self.place_citations(source, true, &mut out);
                        return out;
                    } else if let Some(mapped) = self.index_map.get(&source) {
                        event =
                            crate::urp::citations::chat_annotations_control(*mapped, &citations);
                    }
                }
            }
            UrpStreamEvent::ResponseDone { output, .. } => {
                *output = self.convert_terminal_output(std::mem::take(output));
            }
            _ => {}
        }
        vec![event]
    }
}
