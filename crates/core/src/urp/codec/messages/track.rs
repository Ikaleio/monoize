//! A node on its way to the wire of a stream.

use super::ORIGIN;
use super::write::joined;
use crate::urp::{
    Delta, Kind, Node, Protocol, ReasoningSurface, Shape, codec::stream::take_deltas,
};

#[derive(Debug)]
pub(super) struct Track {
    /// Absent for a node that no event announced.
    pub index: Option<u32>,
    pub shape: Shape,
    /// What the start of the block needs. A block of text or of thoughts can do without.
    pub head: Option<Node>,
    /// The block starts as an upstream of this protocol wrote it.
    pub native: bool,
    /// Whether the signature of the node already has its place.
    pub signed: bool,
    /// See [`is_fragment`].
    pub fragment: bool,
    pub progress: Progress,
    /// What waits for the wire.
    pub pending: Vec<Delta>,
    pub done: bool,
}

/// What the deltas of a node added up to.
#[derive(Debug, Default)]
pub(super) struct Progress {
    /// Bytes of its words or arguments.
    text: usize,
    citations: usize,
    sealed: bool,
    /// The protocol has one form of thinking, so only the form that came first is shown.
    surface: Option<ReasoningSurface>,
    part: u32,
}

impl Track {
    /// `progress` is what the open block already holds of the same thought.
    pub fn new(index: Option<u32>, mut node: Node, done: bool, mut progress: Progress) -> Self {
        let fragment = is_fragment(&node);
        let native = node.layout(ORIGIN).is_some()
            || matches!(&node.kind, Kind::Opaque(opaque) if opaque.origin == ORIGIN);
        let mut pending = Vec::new();
        if native {
            progress = Progress::of(&node);
        } else {
            pending = take_deltas(&mut node);
            pending.retain_mut(|delta| progress.add(delta));
        }
        let shape = node.kind.shape();
        let words = matches!(shape, Shape::Text | Shape::Refusal);
        Self {
            index,
            shape,
            head: (native || !words).then_some(node),
            native,
            signed: false,
            fragment,
            progress,
            pending,
            done,
        }
    }

    pub fn carrier(thought: Node) -> Self {
        Self::new(None, thought, true, Progress::default())
    }

    /// The node after its block had to end early.
    pub fn paused(self) -> Self {
        Self {
            head: None,
            native: false,
            ..self
        }
    }

    /// Takes the complete node, which may hold more than the deltas so far.
    pub fn finish(&mut self, node: Node) {
        self.done = true;
        if self.comes_in_pieces() {
            self.pending.extend(self.progress.rest(node));
        } else {
            self.head = Some(node);
        }
    }

    fn comes_in_pieces(&self) -> bool {
        match self.shape {
            Shape::Text | Shape::Refusal | Shape::FunctionCall | Shape::CustomCall => true,
            Shape::Reasoning => !self.is_redacted(),
            _ => false,
        }
    }

    fn is_redacted(&self) -> bool {
        let head = self.head.as_ref().map(|node| &node.kind);
        matches!(head, Some(Kind::Reasoning(thought)) if thought.redacted)
    }

    /// Whether the node has something for the wire. A thought has it from its start on, because
    /// its block tells the client that the model is at work.
    pub fn is_ready(&self) -> bool {
        let starts = self.head.is_some();
        let has_pending = self.pending.iter().any(has_content);
        match self.shape {
            Shape::Text | Shape::Refusal => starts || has_pending,
            Shape::Reasoning if self.is_redacted() => self.native || self.done,
            Shape::Reasoning | Shape::FunctionCall | Shape::CustomCall => starts || has_pending,
            // Without deltas, only the complete node is worth a block.
            _ => starts && (self.native || self.done),
        }
    }

    /// Whether a fragment can go on in the block of this node after its end.
    pub fn takes_fragment(&self) -> bool {
        match self.shape {
            Shape::Text => true,
            Shape::Reasoning => !self.progress.sealed && !self.is_redacted(),
            _ => false,
        }
    }

    /// Whether the open block of this node may end for `next`.
    pub fn yields_to(&self, next: &Self) -> bool {
        if self.done {
            return true;
        }
        match self.shape {
            Shape::Reasoning => true,
            Shape::Text | Shape::Refusal => !matches!(next.shape, Shape::Text | Shape::Refusal),
            _ => false,
        }
    }
}

/// Whether the node goes on with the words before it. Gemini puts words with a signature into a part
/// of their own, also in the middle of a sentence. Clients of this protocol show each block as a
/// paragraph, so such parts share one.
pub(super) fn is_fragment(node: &Node) -> bool {
    let words = match &node.kind {
        Kind::Text(_) => true,
        Kind::Reasoning(thought) => thought.sealed.is_none(),
        _ => false,
    };
    words && node.layout(Protocol::Gemini).is_some()
}

fn has_content(delta: &Delta) -> bool {
    match delta {
        Delta::Text { text, .. } | Delta::Reasoning { text, .. } => !text.is_empty(),
        _ => true,
    }
}

impl Progress {
    /// What the start of a native block says.
    fn of(node: &Node) -> Self {
        let mut progress = Self::default();
        match &node.kind {
            Kind::Text(text) => {
                progress.text = text.text.len();
                progress.citations = text.citations.len();
            }
            Kind::Reasoning(thought) => {
                progress.text = thought.summary.iter().map(|part| part.text.len()).sum();
                progress.sealed = thought.sealed.is_some();
            }
            Kind::ToolCall(call) => {
                progress.text = call.arguments.as_ref().map_or(0, String::len);
            }
            _ => {}
        }
        progress
    }

    /// For another node of the same thought, whose own words count from zero.
    pub fn same_thought(&self) -> Self {
        Self {
            sealed: self.sealed,
            surface: self.surface,
            ..Self::default()
        }
    }

    /// Counts a delta. Returns `false` for one that the client does not get.
    pub fn add(&mut self, delta: &mut Delta) -> bool {
        match delta {
            Delta::Text {
                text, citations, ..
            } => {
                self.text += text.len();
                self.citations += citations.len();
            }
            Delta::Arguments { text } => self.text += text.len(),
            Delta::Reasoning {
                surface,
                part,
                text,
                ..
            } => {
                if text.is_empty() {
                    return true;
                }
                if self.surface.get_or_insert(*surface) != surface {
                    return false;
                }
                if self.text > 0 && self.part != *part {
                    text.insert_str(0, "\n\n");
                }
                self.part = *part;
                self.text += text.len();
            }
            Delta::Sealed { sealed, complete } => {
                // Some clients keep only the last signature delta. Send one whole envelope.
                let fits = *complete || (sealed.origin == ORIGIN && sealed.model.is_none());
                let repeated = *complete && self.sealed;
                self.sealed |= fits;
                return fits && !repeated;
            }
            _ => {}
        }
        true
    }

    /// What the complete node holds beyond the deltas.
    pub fn rest(&mut self, node: Node) -> Vec<Delta> {
        let tail = |mut text: String| {
            if !text.is_char_boundary(self.text) {
                return String::new();
            }
            text.drain(..self.text);
            text
        };
        match node.kind {
            Kind::Text(text) => vec![Delta::Text {
                text: tail(text.text),
                logprobs: Vec::new(),
                citations: text.citations.into_iter().skip(self.citations).collect(),
            }],
            Kind::Refusal(refusal) => vec![Delta::Text {
                text: tail(refusal.text),
                logprobs: Vec::new(),
                citations: Vec::new(),
            }],
            Kind::Reasoning(thought) if !thought.redacted => {
                let raw = joined(thought.text).filter(|text| !text.is_empty());
                let summary = joined(thought.summary);
                let words = match self.surface {
                    Some(ReasoningSurface::Text) => raw,
                    Some(ReasoningSurface::Summary) => summary,
                    None => raw.or(summary),
                };
                let words = Delta::Reasoning {
                    surface: ReasoningSurface::Summary,
                    part: 0,
                    text: tail(words.unwrap_or_default()),
                    logprobs: Vec::new(),
                };
                let sealed = thought.sealed.filter(|_| !self.sealed);
                self.sealed |= sealed.is_some();
                let sealed = sealed.map(|sealed| Delta::Sealed {
                    sealed,
                    complete: true,
                });
                std::iter::once(words).chain(sealed).collect()
            }
            Kind::ToolCall(call) => {
                let text = tail(call.arguments.unwrap_or_default());
                // The start of the block already says `{}`.
                let told = self.text == 0 && text == "{}";
                (!told)
                    .then_some(Delta::Arguments { text })
                    .into_iter()
                    .collect()
            }
            _ => Vec::new(),
        }
    }
}
