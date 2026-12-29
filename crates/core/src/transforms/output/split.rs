//! Cuts the words of one node into several nodes as they arrive.
//!
//! Citations and scores follow their words. A node that the rule leaves in one piece keeps
//! everything that the provider sent with it.

use super::words::{Surface, Words, appear, delta_for, runs, words_of};
use super::{Outcome, OutputRule};
use crate::urp::{
    Citation, Delta, EventKind, Kind, MessageId, Node, Reasoning, Span, StreamedNode, Text,
    TokenLogprob,
    codec::stream::{apply_delta, take_deltas},
};
use std::collections::{HashMap, VecDeque};

/// What a rule makes of some words, in the order in which the client reads it.
#[derive(Default)]
pub struct Pieces(Vec<Piece>);

enum Piece {
    Text(String),
    Thought(String),
    Gone(Length),
    Added(String),
    Node(Box<Node>),
    End,
}

impl Pieces {
    /// Words of the source as text.
    pub fn text(&mut self, words: String) {
        match self.0.last_mut() {
            _ if words.is_empty() => {}
            Some(Piece::Text(last)) => last.push_str(&words),
            _ => self.0.push(Piece::Text(words)),
        }
    }

    /// Words of the source as a thought.
    pub fn thought(&mut self, words: String) {
        if !words.is_empty() {
            self.0.push(Piece::Thought(words));
        }
    }

    /// Words of the source that the client does not get, such as a tag.
    pub fn leave_out(&mut self, words: &str) {
        self.0.push(Piece::Gone(Length::of(words)));
    }

    /// Text that the source does not have.
    pub fn add(&mut self, text: &str) {
        match self.0.last_mut() {
            Some(Piece::Added(last)) => last.push_str(text),
            _ => self.0.push(Piece::Added(text.to_owned())),
        }
    }

    /// A complete node between the words before and after it.
    pub fn node(&mut self, node: Node) {
        self.0.push(Piece::Node(Box::new(node)));
    }

    /// Ends the current piece, so that later words start a node of their own.
    pub fn end(&mut self) {
        self.0.push(Piece::End);
    }

    /// Cuts a complete text, such as one in the history of a client. Its marker ends the last piece
    /// that is no thought.
    pub fn of(self, mut source: Node) -> Vec<Node> {
        let mut sink = Sink {
            indices: &mut Indices::default(),
            out: &mut Vec::new(),
        };
        let cache = source.cache.take();
        let mut split = Split::new(0, &source);
        if let Kind::Text(text) = source.kind {
            split.citations = text.citations;
        }
        split.cut(self, Vec::new(), &mut sink);
        split.settle(true, 0, &mut sink);
        split.close(&mut sink);
        let mut nodes: Vec<Node> = split.made.into_iter().map(|made| made.node).collect();
        let is_thought = |node: &Node| matches!(node.kind, Kind::Reasoning(_));
        let last = nodes.iter().rposition(|node| !is_thought(node));
        if let Some(node) = nodes.get_mut(last.unwrap_or(0)) {
            node.cache = cache;
        }
        nodes
    }

    /// Whether these are the words of the source and nothing else.
    fn is_uncut(&self, length: usize) -> bool {
        matches!(&self.0[..], [Piece::Text(text) | Piece::Thought(text)] if text.len() == length)
    }
}

/// The indices of the nodes that go out. A piece needs one that no node of the provider has, also
/// none that is still to come. So a later node of the provider moves out of the way.
#[derive(Default)]
pub(super) struct Indices {
    next: u32,
    moved: HashMap<u32, u32>,
}

impl Indices {
    /// The index for a node of the provider that starts now.
    pub fn announce(&mut self, source: u32) -> u32 {
        if source < self.next {
            let index = self.fresh();
            self.moved.insert(source, index);
            return index;
        }
        self.next = source + 1;
        source
    }

    pub fn fresh(&mut self) -> u32 {
        self.next += 1;
        self.next - 1
    }

    pub fn of(&self, source: u32) -> u32 {
        self.moved.get(&source).copied().unwrap_or(source)
    }
}

/// What a node needs from the step around it.
pub(super) struct Flow<'a> {
    pub rule: &'a mut dyn OutputRule,
    pub sink: Sink<'a>,
}

/// Where the pieces go.
pub(super) struct Sink<'a> {
    pub indices: &'a mut Indices,
    pub out: &'a mut Vec<EventKind>,
}

/// A length of words of the source. Citations count characters and scores count bytes.
#[derive(Clone, Copy, Default)]
struct Length {
    chars: u64,
    bytes: usize,
}

impl Length {
    fn of(words: &str) -> Self {
        Self {
            chars: words.chars().count() as u64,
            bytes: words.len(),
        }
    }

    fn add(&mut self, more: Self) {
        self.chars += more.chars;
        self.bytes += more.bytes;
    }
}

pub(super) struct Split {
    index: u32,
    /// The node as it started, without its words.
    source: Node,
    /// Whether all words went into one node, just as they came.
    is_whole: bool,
    /// Whether a text already took the id and the layout of the source.
    is_named: bool,
    /// Whether the client knows the index of the source.
    is_announced: bool,
    /// Words that arrived, and those that the rule already decided on.
    arrived: usize,
    read: Length,
    open: Option<Open>,
    made: Vec<StreamedNode>,
    places: Places,
    scores: Scores,
    /// Citations of words that the rule still holds back.
    citations: Vec<Citation>,
    cited: usize,
}

struct Open {
    index: u32,
    node: Node,
    chars: u64,
}

impl Split {
    pub fn new(index: u32, node: &Node) -> Self {
        let kind = match &node.kind {
            Kind::Reasoning(_) => Kind::Reasoning(Reasoning::default()),
            _ => Kind::Text(Text::default()),
        };
        let source = Node {
            id: node.id.clone(),
            msg: node.msg,
            role: node.role.clone(),
            agent: node.agent.clone(),
            cache: node.cache.clone(),
            signature: node.signature.clone(),
            kind,
            native: node.native.clone(),
        };
        Self {
            index,
            source,
            is_whole: true,
            is_named: false,
            is_announced: false,
            arrived: 0,
            read: Length::default(),
            open: None,
            made: Vec::new(),
            places: Places::default(),
            scores: Scores::default(),
            citations: Vec::new(),
            cited: 0,
        }
    }

    pub fn message(&self) -> Option<MessageId> {
        self.source.msg
    }

    /// Whether the client has the node of the provider, with all of its words so far.
    pub fn is_current(&self) -> bool {
        self.is_whole && self.open.is_some() && self.arrived == self.read.bytes
    }

    /// Whether the rule still has to say something about words that arrived.
    pub fn is_behind(&self) -> bool {
        self.arrived != self.read.bytes
    }

    fn at(&self, surface: Surface, part: u32) -> Words {
        Words {
            node: self.index,
            surface,
            part,
        }
    }

    pub fn delta(&mut self, mut delta: Delta, flow: &mut Flow<'_>) -> Outcome<()> {
        let Some((surface, part, text)) = words_of(&mut delta, false) else {
            if let Some(open) = self.open.as_mut().filter(|_| self.is_whole) {
                apply_delta(&mut open.node, &delta);
                let index = open.index;
                flow.sink.out.push(EventKind::NodeDelta { index, delta });
            }
            return Ok(());
        };
        let text = std::mem::take(text);
        let (logprobs, citations) = match delta {
            Delta::Text {
                logprobs,
                citations,
                ..
            } => (logprobs, citations),
            Delta::Reasoning { logprobs, .. } => (logprobs, Vec::new()),
            _ => (Vec::new(), Vec::new()),
        };
        self.cited += citations.len();
        self.citations.extend(citations);
        let mark = flow.sink.out.len();
        if !text.is_empty() {
            let length = text.len();
            let mut pieces = Pieces::default();
            flow.rule.split(self.at(surface, part), text, &mut pieces)?;
            let at_once = self.scores.add(logprobs, self.arrived, length, &pieces);
            self.arrived += length;
            self.cut(pieces, at_once, &mut flow.sink);
        } else if self.is_whole && self.open.is_some() {
            self.grow(String::new(), logprobs, &mut flow.sink);
        }
        self.settle(false, mark, &mut flow.sink);
        Ok(())
    }

    /// Hands out what the rule held back, and ends the current piece.
    pub fn pause(&mut self, flow: &mut Flow<'_>) -> Outcome<()> {
        self.rest(flow)?;
        self.close(&mut flow.sink);
        Ok(())
    }

    fn rest(&mut self, flow: &mut Flow<'_>) -> Outcome<()> {
        let mut pieces = Pieces::default();
        flow.rule.split_rest(self.index, &mut pieces)?;
        self.cut(pieces, Vec::new(), &mut flow.sink);
        Ok(())
    }

    /// Ends the node. `complete` is its final form from the provider.
    pub fn finish(
        mut self,
        mut complete: Node,
        flow: &mut Flow<'_>,
    ) -> Outcome<(Vec<StreamedNode>, Option<Places>)> {
        let mark = flow.sink.out.len();
        let has_words = runs(&mut complete.kind).iter().any(|run| !run.2.is_empty());
        let is_late = self.arrived == 0 && has_words;
        if is_late {
            for delta in take_deltas(&mut complete) {
                self.delta(delta, flow)?;
            }
        }
        self.rest(flow)?;
        if !self.is_whole
            && let Kind::Text(text) = &mut complete.kind
            && text.citations.len() > self.cited
        {
            self.citations.extend(text.citations.drain(self.cited..));
        }
        self.settle(true, mark, &mut flow.sink);
        if !self.is_whole {
            self.close(&mut flow.sink);
            return Ok((self.made, Some(self.places)));
        }
        let Some(Open { index, node, .. }) = self.open.take() else {
            let index = flow.sink.indices.announce(self.index);
            appear(index, complete.clone(), flow.sink.out);
            self.made.push(streamed(index, complete));
            return Ok((self.made, None));
        };
        match (&mut complete.kind, node.kind) {
            (Kind::Text(complete), Kind::Text(shown)) if !is_late => complete.text = shown.text,
            (complete, shown) => *complete = shown,
        }
        let node = Box::new(complete.clone());
        flow.sink.out.push(EventKind::NodeDone { index, node });
        self.made.push(streamed(index, complete));
        Ok((self.made, None))
    }

    fn cut(&mut self, pieces: Pieces, mut at_once: Vec<TokenLogprob>, sink: &mut Sink<'_>) {
        for piece in pieces.0 {
            match piece {
                Piece::Text(text) => self.keep(false, text, &mut at_once, sink),
                Piece::Thought(text) => self.keep(true, text, &mut at_once, sink),
                Piece::Gone(length) => {
                    self.is_whole = false;
                    self.read.add(length);
                }
                Piece::Added(text) => {
                    self.is_whole = false;
                    self.open(false, sink);
                    self.grow(text, Vec::new(), sink);
                }
                Piece::Node(node) => {
                    self.is_whole = false;
                    self.close(sink);
                    self.insert(*node, sink);
                }
                Piece::End => self.close(sink),
            }
        }
    }

    /// Writes words of the source.
    fn keep(
        &mut self,
        thinks: bool,
        text: String,
        at_once: &mut Vec<TokenLogprob>,
        sink: &mut Sink<'_>,
    ) {
        self.open(thinks, sink);
        let from = self.read;
        self.read.add(Length::of(&text));
        let mut logprobs = self.scores.take(from.bytes, self.read.bytes);
        logprobs.append(at_once);
        if let Some(open) = self.open.as_ref().filter(|_| !thinks) {
            self.places.keep(open, from.chars, self.read.chars);
        }
        self.grow(text, logprobs, sink);
    }

    /// Makes sure that the open piece is a thought or a text.
    fn open(&mut self, thinks: bool, sink: &mut Sink<'_>) {
        let fits = |open: &Open| matches!(open.node.kind, Kind::Reasoning(_)) == thinks;
        if self.open.as_ref().is_some_and(fits) {
            return;
        }
        self.is_whole &= !thinks && !self.is_announced;
        self.close(sink);
        let is_first_text = !thinks && matches!(self.source.kind, Kind::Text(_)) && !self.is_named;
        let mut node = if is_first_text {
            self.is_named = true;
            self.source.clone()
        } else if thinks {
            self.beside(Kind::Reasoning(Reasoning::default()))
        } else {
            self.beside(Kind::Text(Text::default()))
        };
        if !self.is_whole {
            node.signature = None;
        }
        let index = self.next_index(sink);
        sink.out.push(EventKind::NodeStart {
            index,
            node: node.clone().into(),
        });
        self.open = Some(Open {
            index,
            node,
            chars: 0,
        });
    }

    /// A node in the message of the source.
    fn beside(&self, kind: Kind) -> Node {
        let mut node = Node::new(self.source.role.clone(), kind);
        node.msg = self.source.msg;
        node.agent = self.source.agent.clone();
        node
    }

    fn next_index(&mut self, sink: &mut Sink<'_>) -> u32 {
        match std::mem::replace(&mut self.is_announced, true) {
            false => sink.indices.announce(self.index),
            true => sink.indices.fresh(),
        }
    }

    fn grow(&mut self, text: String, scores: Vec<TokenLogprob>, sink: &mut Sink<'_>) {
        let Some(open) = &mut self.open else { return };
        open.chars += text.chars().count() as u64;
        let surface = match open.node.kind {
            Kind::Reasoning(_) => Surface::Reasoning,
            _ => Surface::Answer,
        };
        let mut delta = delta_for(surface, 0, text);
        if let Delta::Text { logprobs, .. } | Delta::Reasoning { logprobs, .. } = &mut delta {
            *logprobs = scores;
        }
        apply_delta(&mut open.node, &delta);
        let index = open.index;
        sink.out.push(EventKind::NodeDelta { index, delta });
    }

    fn close(&mut self, sink: &mut Sink<'_>) {
        if let Some(Open {
            index, mut node, ..
        }) = self.open.take()
        {
            node.signature = None;
            sink.out.push(EventKind::NodeDone {
                index,
                node: node.clone().into(),
            });
            self.made.push(streamed(index, node));
        }
    }

    /// Adds a complete node.
    fn insert(&mut self, node: Node, sink: &mut Sink<'_>) {
        let index = self.next_index(sink);
        let node = Node {
            msg: self.source.msg,
            agent: self.source.agent.clone(),
            ..node
        };
        appear(index, node.clone(), sink.out);
        self.made.push(streamed(index, node));
    }

    /// Hands out the citations whose words went out, or all of them once the node is complete.
    /// `mark` is where the events of this step begin.
    fn settle(&mut self, is_complete: bool, mark: usize, sink: &mut Sink<'_>) {
        for mut citation in std::mem::take(&mut self.citations) {
            if !is_complete && !self.places.reach(&citation) {
                self.citations.push(citation);
                continue;
            }
            let owner = match &self.open {
                Some(open) if self.is_whole => Some(open.index),
                _ => self.places.relocate(&mut citation),
            };
            // Without an owner, no text is left to cite.
            if let Some(index) = owner {
                self.cite(index, citation, mark, sink);
            }
        }
    }

    fn cite(&mut self, index: u32, citation: Citation, mark: usize, sink: &mut Sink<'_>) {
        if let Some(open) = self.open.as_mut().filter(|open| open.index == index) {
            let mut fact = delta_for(Surface::Answer, 0, String::new());
            if let Delta::Text { citations, .. } = &mut fact {
                citations.push(citation.clone());
            }
            apply_delta(&mut open.node, &fact);
            if let Some(EventKind::NodeDelta {
                index: at,
                delta: Delta::Text { citations, .. },
            }) = sink.out[mark..].last_mut()
                && *at == index
            {
                citations.push(citation);
            } else {
                sink.out.push(EventKind::NodeDelta { index, delta: fact });
            }
            return;
        }
        amend(&mut self.made, index, vec![citation], sink.out);
    }
}

/// Adds citations to a node that is already complete.
pub(super) fn amend(
    made: &mut [StreamedNode],
    index: u32,
    citations: Vec<Citation>,
    out: &mut Vec<EventKind>,
) {
    let owner = made.iter_mut().find(|made| made.index == Some(index));
    if let Some(Kind::Text(text)) = owner.map(|made| &mut made.node.kind) {
        text.citations.extend_from_slice(&citations);
        out.push(EventKind::NodeAmend {
            index,
            citations,
            logprobs: Vec::new(),
        });
    }
}

pub(super) fn streamed(index: u32, node: Node) -> StreamedNode {
    StreamedNode {
        index: Some(index),
        node,
    }
}

/// Where the words of a cut text went.
#[derive(Default)]
pub(super) struct Places(Vec<Kept>);

/// Words from `from` to `to` of the source, which start at `at` in the node `index`.
struct Kept {
    index: u32,
    from: u64,
    to: u64,
    at: u64,
}

impl Places {
    fn keep(&mut self, open: &Open, from: u64, to: u64) {
        match self.0.last_mut() {
            Some(last) if last.index == open.index && last.to == from => last.to = to,
            _ => self.0.push(Kept {
                index: open.index,
                from,
                to,
                at: open.chars,
            }),
        }
    }

    /// Whether the first cited word went out, or any word for a citation of the whole text.
    fn reach(&self, citation: &Citation) -> bool {
        let start = citation.answer.map_or(0, |span| span.start);
        self.0.last().is_some_and(|kept| kept.to > start)
    }

    /// Moves a citation to the node that has its first word, and returns the index of that node. A
    /// span that starts in words that are gone starts at the next ones.
    pub fn relocate(&self, citation: &mut Citation) -> Option<u32> {
        let last = self.0.last()?;
        let Some(span) = citation.answer else {
            return Some(last.index);
        };
        let owner = self.0.iter().find(|kept| kept.to > span.start);
        let owner = owner.unwrap_or(last);
        let start = owner.at + span.start.clamp(owner.from, owner.to) - owner.from;
        let end = self
            .0
            .iter()
            .rfind(|kept| kept.index == owner.index && kept.from < span.end)
            .map_or(start, |kept| kept.at + span.end.min(kept.to) - kept.from);
        citation.answer = Some(Span {
            start,
            end: end.max(start),
        });
        Some(owner.index)
    }
}

/// Scores of words that the rule still holds back, each with its bytes in the source.
#[derive(Default)]
struct Scores(VecDeque<(usize, usize, TokenLogprob)>);

impl Scores {
    /// Returns the scores that belong to the only piece. Scores that do not line up with the words
    /// are gone when something was cut out of them, because nobody knows which ones are left.
    fn add(
        &mut self,
        scores: Vec<TokenLogprob>,
        arrived: usize,
        length: usize,
        pieces: &Pieces,
    ) -> Vec<TokenLogprob> {
        let size = |score: &TokenLogprob| {
            let bytes = score.chosen.bytes.as_ref().map(Vec::len);
            bytes.unwrap_or(score.chosen.token.len())
        };
        if self.0.is_empty() && pieces.is_uncut(length) {
            return scores;
        }
        if scores.iter().map(size).sum::<usize>() == length {
            let mut start = arrived;
            for score in scores {
                let end = start + size(&score);
                self.0.push_back((start, end, score));
                start = end;
            }
        }
        Vec::new()
    }

    /// The scores of the words from `from` to `to`. Those of words before that are gone.
    fn take(&mut self, from: usize, to: usize) -> Vec<TokenLogprob> {
        let mut taken = Vec::new();
        while self.0.front().is_some_and(|(_, end, _)| *end <= to) {
            if let Some((start, _, score)) = self.0.pop_front()
                && start >= from
            {
                taken.push(score);
            }
        }
        taken
    }
}
