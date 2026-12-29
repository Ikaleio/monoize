//! Parts that every stream codec shares, and the way between a stream and a complete response.

use crate::payload;
use crate::urp::{
    ApiError, BuiltinCall, Citation, Delta, End, EventKind, Frame, Head, Kind, Layout, Message,
    MessageId, Native, Node, Protocol, Reasoning, ReasoningSurface, ReasoningText, Response, Role,
    Shared, Source, StreamEvent, StreamedNode, TokenLogprob, ToolCall, Transcript,
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use std::io::Read;

/// Builds the events of a stream, and remembers the output that they add up to.
#[derive(Debug, Default)]
pub(super) struct Assembly {
    seq: u64,
    events: Vec<StreamEvent>,
    started: bool,
    ended: bool,
    nodes: Vec<Tracked<Node>>,
    messages: Vec<Tracked<Message>>,
}

#[derive(Debug)]
struct Tracked<T> {
    value: T,
    open: bool,
}

impl Assembly {
    /// Hands out the events of one native frame. A frame without any becomes an echo, so that an
    /// encoder of the same protocol can still write it.
    pub fn take(
        &mut self,
        origin: Protocol,
        name: Option<&str>,
        layout: Option<Layout>,
    ) -> Vec<StreamEvent> {
        if self.events.is_empty() {
            self.push(EventKind::Echo { index: None });
        }
        let mut native = layout.map(|layout| Native::new(origin, layout));
        for event in &mut self.events {
            event.frame = Some(Frame {
                seq: self.seq,
                name: name.map(str::to_owned),
                native: native.take(),
            });
        }
        self.seq += 1;
        std::mem::take(&mut self.events)
    }

    pub fn push(&mut self, kind: EventKind) {
        self.events.push(StreamEvent::new(kind));
    }

    pub fn has_started(&self) -> bool {
        self.started
    }

    pub fn has_ended(&self) -> bool {
        self.ended
    }

    pub fn head(&mut self, head: Head) {
        let head = Box::new(head);
        let started = std::mem::replace(&mut self.started, true);
        self.push(match started {
            true => EventKind::Progress { head },
            false => EventKind::Start { head },
        });
    }

    pub fn open_message(&mut self, message: Message) -> MessageId {
        let id = MessageId(self.messages.len() as u32);
        self.push(EventKind::MessageStart {
            id,
            message: Box::new(message.clone()),
        });
        self.messages.push(Tracked {
            value: message,
            open: true,
        });
        id
    }

    /// Starts a node with what is known so far.
    pub fn open(&mut self, node: Node) -> u32 {
        let index = self.nodes.len() as u32;
        self.push(EventKind::NodeStart {
            index,
            node: Box::new(node.clone()),
        });
        self.nodes.push(Tracked {
            value: node,
            open: true,
        });
        index
    }

    /// A provider can report a completed search next to the text it grounded. Report it before
    /// the parts in this frame without closing any text continued from a previous frame.
    pub fn before_parts(&mut self, node: Node) -> u32 {
        let start = self
            .events
            .iter()
            .position(|event| matches!(&event.kind, EventKind::NodeStart { node, .. } if !matches!(node.kind, Kind::Reasoning(_))));
        let index = self.open(node);
        self.close(index, None);
        if let Some(start) = start {
            self.events[start..].rotate_right(2);
        }
        index
    }

    /// The node as it stands, for a decoder that has to compare or complete it.
    pub fn node(&self, index: u32) -> &Node {
        &self.nodes[index as usize].value
    }

    pub fn is_open(&self, index: u32) -> bool {
        self.nodes[index as usize].open
    }

    /// Adds to a node. Returns whether it was still open.
    pub fn delta(&mut self, index: u32, delta: Delta) -> bool {
        let Tracked { value, open } = &mut self.nodes[index as usize];
        if *open {
            apply_delta(value, &delta);
            self.push(EventKind::NodeDelta { index, delta });
        }
        self.nodes[index as usize].open
    }

    /// Adds facts about the words of a text node, also after its end.
    pub fn amend(&mut self, index: u32, citations: Vec<Citation>, logprobs: Vec<TokenLogprob>) {
        let facts = Delta::Text {
            text: String::new(),
            logprobs: logprobs.clone(),
            citations: citations.clone(),
        };
        if self.is_open(index) {
            self.delta(index, facts);
            return;
        }
        apply_delta(&mut self.nodes[index as usize].value, &facts);
        // A frame can end the text to start a tool call and then cite that same text. Its
        // completion is still local; attach the facts before an encoder can close the part.
        for event in self.events.iter_mut().rev() {
            if let EventKind::NodeDone {
                index: closed,
                node,
            } = &mut event.kind
                && *closed == index
            {
                apply_delta(node, &facts);
                return;
            }
        }
        self.push(EventKind::NodeAmend {
            index,
            citations,
            logprobs,
        });
    }

    /// Ends a node, with its complete form when the provider sent one.
    pub fn close(&mut self, index: u32, complete: Option<Node>) {
        let Tracked { value, open } = &mut self.nodes[index as usize];
        if !std::mem::take(open) {
            return;
        }
        if let Some(complete) = complete {
            let msg = value.msg;
            *value = complete;
            value.msg = msg;
        }
        let node = Box::new(value.clone());
        self.push(EventKind::NodeDone { index, node });
    }

    /// Ends a message and the nodes in it that are still open.
    pub fn close_message(&mut self, id: MessageId, complete: Option<Message>) {
        for index in 0..self.nodes.len() {
            if self.nodes[index].value.msg == Some(id) {
                self.close(index as u32, None);
            }
        }
        let Tracked { value, open } = &mut self.messages[id.0 as usize];
        if !std::mem::take(open) {
            return;
        }
        if let Some(complete) = complete {
            *value = complete;
        }
        let message = Box::new(value.clone());
        self.push(EventKind::MessageDone { id, message });
    }

    /// Every node in the order given, as the final output lists them.
    pub fn streamed(&self, order: impl IntoIterator<Item = u32>) -> Vec<StreamedNode> {
        let entry = |index: u32| StreamedNode {
            index: Some(index),
            node: self.nodes[index as usize].value.clone(),
        };
        order.into_iter().map(entry).collect()
    }

    /// Ends the stream. `output` is the final order, see [`Assembly::streamed`]. A message that got
    /// no node gets an empty one.
    pub fn done(&mut self, mut output: Vec<StreamedNode>, mut end: End) {
        for index in 0..self.nodes.len() {
            self.close(index as u32, None);
        }
        for id in (0..self.messages.len() as u32).map(MessageId) {
            self.close_message(id, None);
            let has_node = output.iter().any(|entry| entry.node.msg == Some(id))
                || self.nodes.iter().any(|node| node.value.msg == Some(id));
            if !has_node {
                let mut node = Node::new(Role::Assistant, Kind::Empty);
                node.msg = Some(id);
                output.push(StreamedNode { index: None, node });
            }
        }
        end.retracted = (0..self.nodes.len() as u32)
            .any(|index| !output.iter().any(|entry| entry.index == Some(index)));
        self.ended = true;
        let messages = self.messages.iter().map(|tracked| tracked.value.clone());
        let messages = messages.collect();
        self.push(EventKind::Done {
            messages,
            output,
            end: Box::new(end),
        });
    }

    pub fn error(&mut self, error: ApiError) {
        self.ended = true;
        self.push(EventKind::Error {
            error: Box::new(error),
        });
    }

    /// The events for a connection that closed. Nothing follows a stream that has ended.
    pub fn disconnected(&mut self) -> Vec<StreamEvent> {
        if !self.ended {
            self.error(ApiError {
                code: Some("upstream_stream_interrupted".into()),
                message: Some("the upstream closed the stream before its end".into()),
                ..ApiError::default()
            });
        }
        std::mem::take(&mut self.events)
    }
}

/// Adds a delta to the node it belongs to.
pub fn apply_delta(node: &mut Node, delta: &Delta) {
    match (delta, &mut node.kind) {
        (
            Delta::Text {
                text,
                logprobs,
                citations,
            },
            Kind::Text(node),
        ) => {
            node.text.push_str(text);
            node.logprobs.extend_from_slice(logprobs);
            node.citations.extend_from_slice(citations);
        }
        (Delta::Text { text, logprobs, .. }, Kind::Refusal(node)) => {
            node.text.push_str(text);
            node.logprobs.extend_from_slice(logprobs);
        }
        (
            Delta::Reasoning {
                surface,
                part,
                text,
                logprobs,
            },
            Kind::Reasoning(node),
        ) => {
            reasoning_part(node, *surface, *part).text.push_str(text);
            node.logprobs.extend_from_slice(logprobs);
        }
        (Delta::Sealed { sealed, complete }, Kind::Reasoning(Reasoning { sealed: held, .. })) => {
            match held {
                Some(held) if !complete => held.value.push_str(&sealed.value),
                held => *held = Some(sealed.clone()),
            }
        }
        (Delta::Sealed { sealed, .. }, Kind::Compaction(node)) => {
            node.sealed = Some(sealed.clone());
        }
        (Delta::Summary { text }, Kind::Compaction(node)) => node.summary = Some(text.clone()),
        (
            Delta::Arguments { text },
            Kind::ToolCall(ToolCall { arguments, .. })
            | Kind::BuiltinCall(BuiltinCall { arguments, .. }),
        ) => arguments.get_or_insert_default().push_str(text),
        (Delta::Recording { data }, Kind::Media(media)) => {
            if let Source::Inline { data: held } = &mut media.source {
                append_base64(held, data);
            }
        }
        (Delta::Transcript { text }, Kind::Media(media)) => {
            let generated = media.generated.get_or_insert_default();
            generated.transcript.get_or_insert_default().push_str(text);
        }
        (Delta::Generated { id, generated }, Kind::Media(media)) => {
            if id.is_some() {
                node.id.clone_from(id);
            }
            merge_generated(media.generated.get_or_insert_default(), generated);
        }
        (Delta::Signature { signature }, _) => node.signature = Some(signature.clone()),
        _ => {}
    }
}

fn reasoning_part(
    node: &mut Reasoning,
    surface: ReasoningSurface,
    part: u32,
) -> &mut ReasoningText {
    let parts = match surface {
        ReasoningSurface::Text => &mut node.text,
        ReasoningSurface::Summary => &mut node.summary,
    };
    let part = part as usize;
    if parts.len() <= part {
        parts.resize_with(part + 1, ReasoningText::default);
    }
    &mut parts[part]
}

fn merge_generated(held: &mut crate::urp::Generated, more: &crate::urp::Generated) {
    let crate::urp::Generated {
        model,
        revised_prompt,
        size,
        quality,
        background,
        output_format,
        transcript,
        expires_at,
        svg_usage,
    } = more;
    for (held, more) in [
        (&mut held.model, model),
        (&mut held.revised_prompt, revised_prompt),
        (&mut held.size, size),
        (&mut held.quality, quality),
        (&mut held.background, background),
        (&mut held.output_format, output_format),
        (&mut held.transcript, transcript),
    ] {
        if more.is_some() {
            held.clone_from(more);
        }
    }
    held.expires_at = expires_at.or(held.expires_at);
    if svg_usage.is_some() {
        held.svg_usage.clone_from(svg_usage);
    }
}

/// Joins two Base64 texts so that the result decodes to the bytes of both. Only the last group of
/// the first one can need new letters.
fn append_base64(held: &mut String, more: &str) {
    if payload::has_large_text(more) {
        let mut text = String::new();
        if payload::text_reader(more)
            .is_ok_and(|mut reader| reader.read_to_string(&mut text).is_ok())
        {
            append_base64(held, &text);
        }
        return;
    }
    if !held.ends_with('=') {
        held.push_str(more);
        return;
    }
    let tail = held.split_off(held.len() - 4);
    let (Ok(mut bytes), Ok(more)) = (BASE64_STANDARD.decode(&tail), BASE64_STANDARD.decode(more))
    else {
        held.push_str(&tail);
        return;
    };
    bytes.extend(more);
    BASE64_STANDARD.encode_string(bytes, held);
}

/// The complete response behind the events of a stream, for a client that did not ask for one.
pub fn collect(events: impl IntoIterator<Item = StreamEvent>) -> Result<Response, Box<ApiError>> {
    let mut head = Head::default();
    let mut usage = None;
    for event in events {
        match event.kind {
            EventKind::Start { head: known } | EventKind::Progress { head: known } => head = *known,
            EventKind::Usage { usage: total } => usage = Some(*total),
            EventKind::Error { error } => return Err(error),
            EventKind::Done {
                messages,
                output,
                mut end,
            } => {
                end.usage = end.usage.or(usage);
                let nodes = output.into_iter().map(|entry| entry.node);
                return Ok(Response {
                    head,
                    output: Transcript::new(messages, nodes),
                    end: *end,
                });
            }
            _ => {}
        }
    }
    Err(Box::new(ApiError {
        message: Some("the stream has no end".into()),
        ..ApiError::default()
    }))
}

/// The events of a complete response, in batches as a decoder hands them out.
pub fn replay(response: Response) -> Vec<Vec<StreamEvent>> {
    let mut assembly = Assembly::default();
    let mut batches = Vec::new();
    let mut cut = |assembly: &mut Assembly| batches.push(std::mem::take(&mut assembly.events));
    assembly.head(response.head);
    // Messages reports the input at the start of a stream.
    if let Some(usage) = &response.end.usage {
        let usage = Box::new(usage.clone());
        assembly.push(EventKind::Usage { usage });
    }
    cut(&mut assembly);
    let Transcript { messages, nodes } = response.output;
    let mut opened: Vec<Option<MessageId>> = vec![None; messages.len()];
    let mut order = Vec::with_capacity(nodes.len());
    let mut nodes = nodes.into_iter().map(Shared::into_inner).peekable();
    while let Some(mut node) = nodes.next() {
        let source = node.msg.map(|id| id.0 as usize);
        let next = nodes
            .peek()
            .and_then(|next| next.msg.map(|id| id.0 as usize));
        if let Some(source) = source.filter(|source| *source < messages.len()) {
            let open = || assembly.open_message(messages[source].clone().into_inner());
            node.msg = Some(*opened[source].get_or_insert_with(open));
        }
        if node.kind == Kind::Empty {
            cut(&mut assembly);
            continue;
        }
        let complete = node.clone();
        let deltas = take_deltas(&mut node);
        let index = assembly.open(node);
        cut(&mut assembly);
        for delta in deltas {
            assembly.delta(index, delta);
            cut(&mut assembly);
        }
        assembly.close(index, Some(complete));
        if let Some(id) = assembly.node(index).msg
            && source != next
        {
            assembly.close_message(id, None);
        }
        cut(&mut assembly);
        order.push(index);
    }
    let output = assembly.streamed(order);
    assembly.done(output, response.end);
    cut(&mut assembly);
    batches
}

/// Moves the text of a node into deltas, so that the node announces only what it is.
pub(crate) fn take_deltas(node: &mut Node) -> Vec<Delta> {
    match &mut node.kind {
        Kind::Text(text) => vec![Delta::Text {
            text: std::mem::take(&mut text.text),
            logprobs: std::mem::take(&mut text.logprobs),
            citations: std::mem::take(&mut text.citations),
        }],
        Kind::Refusal(refusal) => vec![Delta::Text {
            text: std::mem::take(&mut refusal.text),
            logprobs: std::mem::take(&mut refusal.logprobs),
            citations: Vec::new(),
        }],
        Kind::Reasoning(reasoning) => {
            let mut deltas = Vec::new();
            for (surface, parts) in [
                (ReasoningSurface::Summary, &mut reasoning.summary),
                (ReasoningSurface::Text, &mut reasoning.text),
            ] {
                for (part, text) in (0..).zip(std::mem::take(parts)) {
                    deltas.push(Delta::Reasoning {
                        surface,
                        part,
                        text: text.text,
                        logprobs: Vec::new(),
                    });
                }
            }
            let sealed = reasoning.sealed.take_if(|_| !reasoning.redacted);
            deltas.extend(sealed.map(|sealed| Delta::Sealed {
                sealed,
                complete: true,
            }));
            deltas
        }
        Kind::ToolCall(call) => call
            .arguments
            .take()
            .map(|text| Delta::Arguments { text })
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}
