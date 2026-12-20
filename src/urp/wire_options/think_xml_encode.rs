use crate::urp::{Node, NodeDelta, NodeHeader, OrdinaryRole, TerminalNode, UrpStreamEvent};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlainKind {
    Content,
    Summary,
}

enum NodeMode {
    /// `NodeStart` withheld until the first delta decides the mode (TXO-3).
    Pending(Box<UrpStreamEvent>),
    PassThrough,
    Converted {
        kind: PlainKind,
        text: String,
        id: Option<String>,
    },
    /// `C` emitted for the current segment; later plain text resumes the node (TXO-3).
    Closed(PlainKind),
    /// Later plain text, held until no other stream node is open (TXO-3).
    Resumed {
        kind: PlainKind,
        text: String,
    },
}

#[derive(Default)]
pub(super) struct EncodeState {
    tag: String,
    next_index: u32,
    /// Output index of each source node's current segment.
    index_map: HashMap<u32, u32>,
    nodes: HashMap<u32, NodeMode>,
    /// Started source nodes without a `NodeDone` or closed segment.
    open: HashSet<u32>,
    /// Closed output segments of each converted source node.
    segments: HashMap<u32, Vec<(u32, Node)>>,
}

fn plain_text<'a>(
    content: Option<&'a str>,
    summary: Option<&'a str>,
) -> Option<(PlainKind, &'a str)> {
    content
        .filter(|text| !text.is_empty())
        .map(|text| (PlainKind::Content, text))
        .or_else(|| {
            summary
                .filter(|text| !text.is_empty())
                .map(|text| (PlainKind::Summary, text))
        })
}

fn text_node(id: Option<String>, content: String) -> Node {
    Node::Text {
        logprobs: None,
        signature: None,
        citations: Vec::new(),
        id,
        role: OrdinaryRole::Assistant,
        content,
        phase: None,
        extra_body: HashMap::new(),
        cache_breakpoint: None,
    }
}

fn text_header(id: Option<String>) -> NodeHeader {
    NodeHeader::Text {
        signature: None,
        citations: Vec::new(),
        id,
        role: OrdinaryRole::Assistant,
        phase: None,
    }
}

fn text_delta(node_index: u32, content: String) -> UrpStreamEvent {
    UrpStreamEvent::NodeDelta {
        node_index,
        delta: NodeDelta::Text {
            logprobs: None,
            signature: None,
            citations: Vec::new(),
            content,
        },
        usage: None,
        extra_body: HashMap::new(),
    }
}

fn tagged_content(node: &mut Node, tag: &str) -> Option<(Option<String>, String)> {
    let Node::Reasoning {
        id,
        content,
        summary,
        ..
    } = node
    else {
        return None;
    };
    let (_, plain) = plain_text(content.as_deref(), summary.as_deref())?;
    Some((id.take(), format!("<{tag}>{plain}</{tag}>")))
}

/// TXO-2: only plain reasoning becomes tagged assistant text.
pub(super) fn convert_node(node: &mut Node, tag: &str) {
    if let Some((id, content)) = tagged_content(node, tag) {
        *node = text_node(id, content);
    }
}

impl EncodeState {
    pub(super) fn new(tag: &str) -> Self {
        Self {
            tag: tag.to_owned(),
            ..Default::default()
        }
    }

    fn allocate(&mut self) -> u32 {
        let index = self.next_index;
        self.next_index += 1;
        index
    }

    fn output_index(&mut self, source: u32) -> u32 {
        if let Some(out) = self.index_map.get(&source) {
            return *out;
        }
        let out = self.allocate();
        self.index_map.insert(source, out);
        out
    }

    /// TXO-3: closes every open converted node except `keep`, in output order.
    fn close_open_nodes(&mut self, keep: Option<u32>, events: &mut Vec<UrpStreamEvent>) {
        let mut open: Vec<(u32, u32)> = self
            .nodes
            .iter()
            .filter(|(source, mode)| {
                Some(**source) != keep && matches!(mode, NodeMode::Converted { .. })
            })
            .map(|(source, _)| (self.index_map[source], *source))
            .collect();
        open.sort_unstable();
        for (_, source) in open {
            self.close_node(source, events);
        }
    }

    fn close_node(&mut self, source: u32, events: &mut Vec<UrpStreamEvent>) {
        let Some(NodeMode::Converted { kind, text, id }) = self.nodes.remove(&source) else {
            return;
        };
        self.nodes.insert(source, NodeMode::Closed(kind));
        self.open.remove(&source);
        let node_index = self.index_map[&source];
        let tag = &self.tag;
        let node = text_node(id, format!("<{tag}>{text}</{tag}>"));
        events.push(text_delta(node_index, format!("</{tag}>")));
        self.finish_segment(source, node_index, node, events);
    }

    fn finish_segment(
        &mut self,
        source: u32,
        node_index: u32,
        node: Node,
        events: &mut Vec<UrpStreamEvent>,
    ) {
        self.segments
            .entry(source)
            .or_default()
            .push((node_index, node.clone()));
        events.push(UrpStreamEvent::NodeDone {
            node_index,
            node,
            usage: None,
            extra_body: HashMap::new(),
        });
    }

    fn complete_segment(
        &mut self,
        source: u32,
        node_index: u32,
        id: Option<String>,
        content: String,
        events: &mut Vec<UrpStreamEvent>,
    ) {
        events.push(UrpStreamEvent::NodeStart {
            node_index,
            header: text_header(id.clone()),
            extra_body: HashMap::new(),
        });
        let node = text_node(id, content.clone());
        events.push(text_delta(node_index, content));
        self.finish_segment(source, node_index, node, events);
    }

    /// Emits held resumed text as complete text segments once `force` is set or no other
    /// stream node is open, so node completion stays in output-index order (TXO-3).
    fn flush_resumed(&mut self, force: bool, events: &mut Vec<UrpStreamEvent>) {
        if !force && !self.open.is_empty() {
            return;
        }
        let mut sources: Vec<u32> = self
            .nodes
            .iter()
            .filter(|(_, mode)| matches!(mode, NodeMode::Resumed { .. }))
            .map(|(source, _)| *source)
            .collect();
        sources.sort_unstable();
        for source in sources {
            let Some(NodeMode::Resumed { kind, text }) = self.nodes.remove(&source) else {
                continue;
            };
            self.nodes.insert(source, NodeMode::Closed(kind));
            let node_index = self.allocate();
            self.index_map.insert(source, node_index);
            let tag = &self.tag;
            let content = format!("<{tag}>{text}</{tag}>");
            self.complete_segment(source, node_index, None, content, events);
        }
    }

    /// STR-8c: each entry takes the output index its source node was streamed under. A converted
    /// source expands into its streamed segments. Streamed entries keep output-index order and
    /// precede the entries the stream never announced.
    fn convert_terminal_output(&mut self, output: Vec<TerminalNode>) -> Vec<TerminalNode> {
        let mut streamed = Vec::with_capacity(output.len());
        let mut unannounced = Vec::new();
        for TerminalNode {
            node_index,
            mut node,
        } in output
        {
            let source = node_index
                .and_then(|source| self.index_map.remove(&source).map(|out| (source, out)));
            let Some((source, out)) = source else {
                convert_node(&mut node, &self.tag);
                unannounced.push(TerminalNode::unannounced(node));
                continue;
            };
            if let Some(segments) = self.segments.remove(&source) {
                streamed.extend(
                    segments
                        .into_iter()
                        .map(|(out, node)| TerminalNode::streamed(out, node)),
                );
                continue;
            }
            if !matches!(self.nodes.get(&source), Some(NodeMode::PassThrough)) {
                convert_node(&mut node, &self.tag);
            }
            // A pending reasoning node never had its start forwarded.
            if matches!(self.nodes.get(&source), Some(NodeMode::Pending(_))) {
                unannounced.push(TerminalNode::unannounced(node));
            } else {
                streamed.push(TerminalNode::streamed(out, node));
            }
        }
        streamed.sort_unstable_by_key(|entry| entry.node_index);
        streamed.extend(unannounced);
        streamed
    }

    pub(super) fn apply(&mut self, event: UrpStreamEvent) -> Vec<UrpStreamEvent> {
        let mut events = Vec::new();
        match &event {
            UrpStreamEvent::NodeStart {
                header: NodeHeader::NextDownstreamEnvelopeExtra,
                ..
            } => {}
            UrpStreamEvent::NodeStart { node_index, .. }
            | UrpStreamEvent::NodeDelta { node_index, .. }
            | UrpStreamEvent::NodeDone { node_index, .. } => {
                self.close_open_nodes(Some(*node_index), &mut events);
            }
            UrpStreamEvent::ResponseDone { .. } => {
                self.close_open_nodes(None, &mut events);
                self.flush_resumed(true, &mut events);
                self.convert_event(event, &mut events);
                return events;
            }
            _ => {}
        }
        self.convert_event(event, &mut events);
        self.flush_resumed(false, &mut events);
        events
    }

    fn convert_event(&mut self, mut event: UrpStreamEvent, events: &mut Vec<UrpStreamEvent>) {
        match &mut event {
            UrpStreamEvent::NodeStart {
                node_index, header, ..
            } => {
                let source = *node_index;
                if !matches!(header, NodeHeader::NextDownstreamEnvelopeExtra) {
                    self.open.insert(source);
                }
                *node_index = self.output_index(source);
                if matches!(header, NodeHeader::Reasoning { .. }) {
                    self.nodes
                        .insert(source, NodeMode::Pending(Box::new(event)));
                    return;
                }
            }
            UrpStreamEvent::NodeDelta {
                node_index, delta, ..
            } => {
                let source = *node_index;
                *node_index = self.output_index(source);
                if let NodeDelta::Reasoning {
                    content, summary, ..
                } = delta
                    && self.convert_delta(source, *node_index, content, summary, events)
                {
                    return;
                }
            }
            UrpStreamEvent::NodeDone {
                node_index, node, ..
            } => {
                let source = *node_index;
                *node_index = self.output_index(source);
                self.open.remove(&source);
                if self.convert_done(source, *node_index, node, events) {
                    return;
                }
            }
            UrpStreamEvent::ProviderControl {
                event_name, data, ..
            } => {
                // TXO-5: late citations follow their text node's output index.
                if let Some((source, citations)) =
                    crate::urp::citations::parse_chat_annotations_control(event_name, data)
                {
                    let out = self.output_index(source);
                    event = crate::urp::citations::chat_annotations_control(out, &citations);
                }
            }
            UrpStreamEvent::ResponseDone { output, .. } => {
                *output = self.convert_terminal_output(std::mem::take(output));
            }
            _ => {}
        }
        events.push(event);
    }

    /// Returns whether the original delta was consumed by a converted segment.
    fn convert_delta(
        &mut self,
        source: u32,
        node_index: u32,
        content: &mut Option<String>,
        summary: &mut Option<String>,
        events: &mut Vec<UrpStreamEvent>,
    ) -> bool {
        let Some(mode) = self.nodes.get_mut(&source) else {
            return false;
        };
        let mut take_plain = |kind| match kind {
            PlainKind::Content => content.take_if(|text| !text.is_empty()),
            PlainKind::Summary => summary.take_if(|text| !text.is_empty()),
        };
        match mode {
            NodeMode::Pending(start) => {
                let (kind, text) = if let Some(text) = take_plain(PlainKind::Content) {
                    (PlainKind::Content, text)
                } else if let Some(text) = take_plain(PlainKind::Summary) {
                    (PlainKind::Summary, text)
                } else {
                    Self::release_pending(mode, events);
                    return false;
                };
                let UrpStreamEvent::NodeStart {
                    header: NodeHeader::Reasoning { id, .. },
                    ..
                } = start.as_mut()
                else {
                    unreachable!("only reasoning starts are held");
                };
                let id = id.take();
                events.push(UrpStreamEvent::NodeStart {
                    node_index,
                    header: text_header(id.clone()),
                    extra_body: HashMap::new(),
                });
                events.push(text_delta(node_index, format!("<{}>{text}", self.tag)));
                *mode = NodeMode::Converted { kind, text, id };
            }
            NodeMode::Converted { kind, text, .. } => {
                if let Some(fragment) = take_plain(*kind) {
                    text.push_str(&fragment);
                    events.push(text_delta(node_index, fragment));
                }
            }
            NodeMode::Closed(kind) => {
                if let Some(text) = take_plain(*kind) {
                    *mode = NodeMode::Resumed { kind: *kind, text };
                }
            }
            NodeMode::Resumed { kind, text } => {
                if let Some(fragment) = take_plain(*kind) {
                    text.push_str(&fragment);
                }
            }
            NodeMode::PassThrough => return false,
        }
        true
    }

    fn release_pending(mode: &mut NodeMode, events: &mut Vec<UrpStreamEvent>) {
        if let NodeMode::Pending(start) = std::mem::replace(mode, NodeMode::PassThrough) {
            events.push(*start);
        }
    }

    fn convert_done(
        &mut self,
        source: u32,
        out: u32,
        node: &mut Node,
        events: &mut Vec<UrpStreamEvent>,
    ) -> bool {
        match self.nodes.get_mut(&source) {
            Some(NodeMode::Converted { id, .. }) => {
                if id.is_none() && !self.segments.contains_key(&source) {
                    *id = node.id().cloned();
                }
                self.close_node(source, events);
            }
            Some(NodeMode::Closed(_) | NodeMode::Resumed { .. }) => {}
            Some(mode @ NodeMode::Pending(_)) => {
                if let Some((id, content)) = tagged_content(node, &self.tag) {
                    self.nodes.remove(&source);
                    self.complete_segment(source, out, id, content, events);
                } else {
                    Self::release_pending(mode, events);
                    return false;
                }
            }
            Some(NodeMode::PassThrough) | None => return false,
        }
        true
    }
}
