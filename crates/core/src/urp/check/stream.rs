//! The order of a stream, and whether its three tellings of the output agree.

use super::Report;
use super::codec::bare;
use crate::urp::{
    BuiltinTool, Delta, EventKind, Frame, Kind, Message, MessageId, Node, ReasoningSurface,
    StreamEvent, StreamedNode, Transcript,
};
use std::collections::BTreeMap;

/// Feed it every event in order, then call [`StreamCheck::finish`].
#[derive(Debug, Default)]
pub struct StreamCheck {
    report: Report,
    events: usize,
    started: bool,
    ended: bool,
    last_seq: Option<u64>,
    /// Whether each message that started is done.
    messages: BTreeMap<MessageId, bool>,
    nodes: BTreeMap<u32, Progress>,
}

#[derive(Debug)]
struct Progress {
    node: Node,
    done: bool,
    words: BTreeMap<Words, String>,
}

/// Text that deltas add up to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Words {
    Text,
    Reasoning { summary: bool, part: u32 },
    Arguments,
    Transcript,
}

impl StreamCheck {
    pub fn push(&mut self, event: &StreamEvent) {
        let place = format!("events.{}", self.events);
        self.events += 1;
        self.frame(&place, event.frame.as_ref());
        self.report.rule(!self.ended, &place, "comes after the end");
        if !matches!(
            event.kind,
            EventKind::Start { .. } | EventKind::Error { .. } | EventKind::Opaque { .. }
        ) {
            self.report
                .rule(self.started, &place, "comes before `start`");
        }
        match &event.kind {
            EventKind::Start { .. } => {
                self.report.rule(!self.started, &place, "starts twice");
                self.started = true;
            }
            EventKind::MessageStart { id, .. } => {
                let new = self.messages.insert(*id, false).is_none();
                self.report.rule(new, &place, "starts a message twice");
            }
            EventKind::MessageDone { id, .. } => self.message_done(&place, *id),
            EventKind::NodeStart { index, node } => self.node_start(&place, *index, node),
            EventKind::NodeDelta { index, delta } => self.delta(&place, *index, delta),
            EventKind::NodeDone { index, node } => self.node_done(&place, *index, node),
            EventKind::NodeAmend {
                index,
                citations,
                logprobs,
            } => match self.nodes.get_mut(index) {
                Some(Progress {
                    node:
                        Node {
                            kind: Kind::Text(text),
                            ..
                        },
                    done: true,
                    ..
                }) => {
                    text.citations.extend_from_slice(citations);
                    text.logprobs.extend_from_slice(logprobs);
                }
                _ => self
                    .report
                    .rule(false, &place, "amends no finished text node"),
            },
            EventKind::Done {
                messages,
                output,
                end,
            } => {
                self.done(&place, messages, output, end.retracted);
                self.report.end(end);
                self.ended = true;
            }
            EventKind::Error { .. } => self.ended = true,
            EventKind::Echo { index } => {
                let known = index.is_none_or(|index| self.nodes.contains_key(&index));
                self.report.rule(known, &place, "repeats an unknown node");
            }
            EventKind::Progress { .. } | EventKind::Usage { .. } | EventKind::Opaque { .. } => {}
        }
    }

    pub fn finish(mut self) -> Vec<String> {
        self.report
            .rule(self.ended, "stream", "has no `done` or `error`");
        self.report.0
    }

    fn frame(&mut self, place: &str, frame: Option<&Frame>) {
        let Some(frame) = frame else { return };
        let order = self.last_seq.map(|last| frame.seq.cmp(&last));
        self.report.rule(
            order != Some(std::cmp::Ordering::Less),
            place,
            "goes back to an earlier frame",
        );
        if order == Some(std::cmp::Ordering::Equal) {
            self.report.rule(
                frame.native.is_none(),
                place,
                "repeats the layout of its frame",
            );
        }
        self.last_seq = Some(frame.seq);
    }

    fn message_done(&mut self, place: &str, id: MessageId) {
        let open = self.messages.insert(id, true) == Some(false);
        self.report
            .rule(open, place, "closes a message that is not open");
        let closed = self
            .nodes
            .values()
            .all(|progress| progress.done || progress.node.msg != Some(id));
        self.report
            .rule(closed, place, "closes a message with an open node");
    }

    fn node_start(&mut self, place: &str, index: u32, node: &Node) {
        if let Some(id) = node.msg {
            let open = self.messages.get(&id) == Some(&false);
            self.report
                .rule(open, place, "starts a node in a message that is not open");
        }
        let progress = Progress {
            node: node.clone(),
            done: false,
            words: words(node),
        };
        let new = self.nodes.insert(index, progress).is_none();
        self.report.rule(new, place, "starts a node twice");
    }

    fn delta(&mut self, place: &str, index: u32, delta: &Delta) {
        let Some(progress) = self.nodes.get_mut(&index).filter(|progress| !progress.done) else {
            return self
                .report
                .rule(false, place, "adds to a node that is not open");
        };
        let fits = delta_fits(delta, &progress.node.kind);
        self.report
            .rule(fits, place, "is a delta for another kind of node");
        let (key, text) = match delta {
            Delta::Text { text, .. } => (Words::Text, text),
            Delta::Arguments { text } => (Words::Arguments, text),
            Delta::Transcript { text } => (Words::Transcript, text),
            Delta::Reasoning {
                surface,
                part,
                text,
                ..
            } => {
                let summary = *surface == ReasoningSurface::Summary;
                (
                    Words::Reasoning {
                        summary,
                        part: *part,
                    },
                    text,
                )
            }
            _ => return,
        };
        progress.words.entry(key).or_default().push_str(text);
    }

    fn node_done(&mut self, place: &str, index: u32, node: &Node) {
        let Some(progress) = self.nodes.get_mut(&index).filter(|progress| !progress.done) else {
            return self
                .report
                .rule(false, place, "closes a node that is not open");
        };
        let same_kind =
            std::mem::discriminant(&progress.node.kind) == std::mem::discriminant(&node.kind);
        let image = is_image_call(&progress.node.kind) && matches!(node.kind, Kind::Media(_));
        self.report
            .rule(same_kind || image, place, "closes a node of another kind");
        let complete = words(node);
        let agrees = progress.words.iter().all(|(key, sent)| {
            sent.is_empty()
                || (*key == Words::Arguments && search_arguments(node, sent))
                || complete
                    .get(key)
                    .is_some_and(|text| text.starts_with(sent.as_str()))
        });
        self.report
            .rule(agrees, place, "takes back text that a delta already sent");
        progress.node = node.clone();
        progress.done = true;
    }

    fn done(
        &mut self,
        place: &str,
        messages: &[Message],
        output: &[StreamedNode],
        retracted: bool,
    ) {
        for (index, progress) in &self.nodes {
            self.report.rule(
                progress.done,
                place,
                format_args!("node {index} is still open"),
            );
            let present = output.iter().any(|streamed| streamed.index == Some(*index));
            self.report.rule(
                present || retracted,
                place,
                format_args!("node {index} is missing"),
            );
        }
        for (id, done) in &self.messages {
            self.report
                .rule(*done, place, format_args!("message {} is still open", id.0));
        }
        for StreamedNode { index, node } in output {
            let Some(index) = index else { continue };
            let agrees = self
                .nodes
                .get(index)
                .is_some_and(|progress| bare(&progress.node) == bare(node));
            self.report.rule(
                agrees,
                place,
                format_args!("node {index} differs from its `node_done`"),
            );
        }
        let nodes = output.iter().map(|streamed| streamed.node.clone());
        let output = Transcript::new(messages.iter().cloned(), nodes);
        self.report.output(&output);
    }
}

/// A completed hosted search promotes its query out of the streamed JSON arguments.
fn search_arguments(node: &Node, sent: &str) -> bool {
    let Kind::BuiltinCall(call) = &node.kind else {
        return false;
    };
    let Some(crate::urp::SearchAction::Search {
        query: Some(query), ..
    }) = call
        .search
        .as_ref()
        .and_then(|search| search.action.as_ref())
    else {
        return false;
    };
    crate::urp::codec::search::split_query(sent)
        .is_some_and(|(words, rest)| words == *query && rest == call.arguments)
}

fn is_image_call(kind: &Kind) -> bool {
    matches!(kind, Kind::BuiltinCall(call) if call.tool == BuiltinTool::ImageGeneration)
}

fn delta_fits(delta: &Delta, kind: &Kind) -> bool {
    match delta {
        Delta::Text { .. } => matches!(kind, Kind::Text(_) | Kind::Refusal(_)),
        Delta::Reasoning { .. } | Delta::ReasoningPartDone { .. } => {
            matches!(kind, Kind::Reasoning(_))
        }
        Delta::Sealed { .. } => matches!(kind, Kind::Reasoning(_) | Kind::Compaction(_)),
        Delta::Signature { .. } => !matches!(kind, Kind::Reasoning(_) | Kind::Empty),
        Delta::Arguments { .. } => matches!(kind, Kind::ToolCall(_) | Kind::BuiltinCall(_)),
        Delta::Preview { .. } => matches!(kind, Kind::Media(_)) || is_image_call(kind),
        Delta::Recording { .. } | Delta::Transcript { .. } | Delta::Generated { .. } => {
            matches!(kind, Kind::Media(_))
        }
        Delta::Summary { .. } => matches!(kind, Kind::Compaction(_)),
        Delta::Opaque { .. } => true,
    }
}

fn words(node: &Node) -> BTreeMap<Words, String> {
    let mut words = BTreeMap::new();
    let mut add = |key, text: &str| words.insert(key, text.to_owned());
    match &node.kind {
        Kind::Text(text) => {
            add(Words::Text, &text.text);
        }
        Kind::Refusal(refusal) => {
            add(Words::Text, &refusal.text);
        }
        Kind::Reasoning(reasoning) => {
            for (summary, parts) in [(false, &reasoning.text), (true, &reasoning.summary)] {
                for (part, text) in (0..).zip(parts) {
                    add(Words::Reasoning { summary, part }, &text.text);
                }
            }
        }
        Kind::ToolCall(call) => {
            add(
                Words::Arguments,
                call.arguments.as_deref().unwrap_or_default(),
            );
        }
        Kind::BuiltinCall(call) => {
            add(
                Words::Arguments,
                call.arguments.as_deref().unwrap_or_default(),
            );
        }
        Kind::Media(media) => {
            let generated = media.generated.as_ref();
            let transcript = generated.and_then(|media| media.transcript.as_deref());
            add(Words::Transcript, transcript.unwrap_or_default());
        }
        _ => {}
    }
    words
}
