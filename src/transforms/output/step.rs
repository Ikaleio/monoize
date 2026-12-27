//! Runs one rule on the events of a stream or on a complete response.

use super::chain::Chain;
use super::edit::Edited;
use super::enclose::Late;
use super::split::{Flow, Indices, Places, Sink, Split, amend, streamed};
use super::summarize::Summarized;
use super::words::appear;
use super::{Opening, Outcome, OutputRule, Verdict};
use crate::payload;
use crate::urp::{
    Citation, Delta, EventKind, Frame, Kind, Node, ReasoningSurface, Response, Shape, Shared,
    StreamEvent, StreamedNode, TokenLogprob,
    codec::{ends_answer, stream::take_deltas},
};
use std::collections::{BTreeSet, HashMap};
use std::mem::Discriminant;

/// A rule at work on one response.
pub struct OutputStep {
    pub(super) rule: Box<dyn OutputRule>,
    /// The nodes of the provider that the rule does not simply keep.
    pub(super) nodes: HashMap<u32, State>,
    pub(super) indices: Indices,
    /// The nodes that the client sees and that are not complete.
    pub(super) growing: BTreeSet<u32>,
    /// The thoughts among them that are written as text.
    pub(super) enclosed: Vec<u32>,
    pub(super) chain: Chain,
}

pub(super) enum State {
    Dropped,
    Held,
    /// Its state is not that of a thought, see [`OutputRule::seal`].
    Compaction,
    Edited(Box<Edited>),
    /// The second value is there while another node interrupts an enclosed thought.
    Split(Box<Split>, Option<Box<Late>>),
    Summarized(Summarized),
    Settled(Vec<StreamedNode>, Fate),
}

/// What became of the words of a complete node.
pub(super) enum Fate {
    Same,
    Changed,
    /// They are in other nodes, or in a node of another kind.
    Cut(Places),
}

impl OutputStep {
    pub fn new(rule: Box<dyn OutputRule>) -> Self {
        Self {
            rule,
            nodes: HashMap::new(),
            indices: Indices::default(),
            growing: BTreeSet::new(),
            enclosed: Vec::new(),
            chain: Chain::default(),
        }
    }

    /// Moves the rule out, for a thread that needs to own it.
    pub(in crate::transforms) fn take(&mut self) -> Self {
        struct Gone;
        impl OutputRule for Gone {}
        std::mem::replace(self, Self::new(Box::new(Gone)))
    }

    /// Whether these events reach the rule itself, and not only what it decided before.
    pub(in crate::transforms) fn needs_rule(&self, batch: &[StreamEvent]) -> bool {
        batch.iter().any(|event| match &event.kind {
            EventKind::NodeStart { .. } | EventKind::Done { .. } => true,
            EventKind::NodeDelta { index, .. } => {
                matches!(
                    self.nodes.get(index),
                    Some(State::Edited(_) | State::Split(..))
                )
            }
            EventKind::NodeDone { index, .. } => {
                matches!(
                    self.nodes.get(index),
                    Some(State::Held | State::Edited(_) | State::Split(..))
                )
            }
            _ => false,
        })
    }

    pub fn response(&mut self, response: &mut Response) -> Outcome<()> {
        self.rule.head(&mut response.head);
        if let Some(native) = &mut response.head.native {
            self.rule.layout(native);
        }
        let nodes = std::mem::take(&mut response.output.nodes);
        for (index, node) in (0..).zip(nodes) {
            let made = self.complete(index, node.into_inner())?;
            let made = made.into_iter().map(Shared::from);
            response.output.nodes.extend(made);
        }
        Ok(())
    }

    /// Runs the rule on the events of one native frame.
    pub fn events(&mut self, batch: Vec<StreamEvent>) -> Outcome<Vec<StreamEvent>> {
        let outline: Vec<Outline> = batch.iter().map(|event| Outline::of(&event.kind)).collect();
        let is_ending = batch.iter().any(ends_answer);
        let mut kinds = Vec::with_capacity(batch.len());
        let mut frames = Vec::with_capacity(batch.len());
        for StreamEvent { mut frame, kind } in batch {
            if let Some(native) = frame.as_mut().and_then(|frame| frame.native.as_mut()) {
                self.rule.layout(native);
            }
            frames.push(frame);
            self.event(kind, &mut kinds)?;
        }
        // The client can stop at the finish reason, so it must not come before what is held back.
        // Without its layout, the encoder writes the reason at the very end.
        let is_early = is_ending && self.holds_back();
        if is_early || !kinds.iter().map(Outline::of).eq(outline) {
            let seq = frames.iter().flatten().map(|frame| frame.seq).next();
            let frame = seq.map(|seq| Frame {
                seq,
                name: None,
                native: None,
            });
            frames = vec![frame; kinds.len()];
        }
        let events = kinds.into_iter().zip(frames);
        Ok(events
            .map(|(kind, frame)| StreamEvent { frame, kind })
            .collect())
    }

    fn event(&mut self, event: EventKind, out: &mut Vec<EventKind>) -> Outcome<()> {
        match event {
            EventKind::Start { mut head } => {
                self.rule.head(&mut head);
                out.push(EventKind::Start { head });
            }
            EventKind::Progress { mut head } => {
                self.rule.head(&mut head);
                out.push(EventKind::Progress { head });
            }
            EventKind::NodeStart { index, node } => self.start(index, *node, out)?,
            EventKind::NodeDelta { index, delta } => self.delta(index, delta, out)?,
            EventKind::NodeDone { index, node } => self.done(index, *node, out)?,
            EventKind::NodeAmend {
                index,
                citations,
                logprobs,
            } => self.amend(index, citations, logprobs, out),
            EventKind::Echo { index: Some(index) } => {
                if self.is_current(index) {
                    let index = Some(self.indices.of(index));
                    out.push(EventKind::Echo { index });
                }
            }
            EventKind::MessageDone { id, message } => {
                self.resume(Some(id), out)?;
                out.push(EventKind::MessageDone { id, message });
            }
            EventKind::Done {
                messages,
                output,
                end,
            } => {
                let output = self.finish(output)?;
                out.push(EventKind::Done {
                    messages,
                    output,
                    end,
                });
            }
            other => out.push(other),
        }
        Ok(())
    }

    /// Whether the client may still lack something that arrived.
    fn holds_back(&self) -> bool {
        self.nodes.values().any(|state| match state {
            State::Held => true,
            State::Edited(edited) => !edited.is_current(),
            State::Split(_, Some(late)) => !late.deltas.is_empty(),
            State::Split(split, None) => split.is_behind(),
            _ => false,
        })
    }

    /// Whether the client has the node with the words of the provider, so that a frame which repeats
    /// them still tells the truth.
    fn is_current(&self, index: u32) -> bool {
        match self.nodes.get(&index) {
            None | Some(State::Compaction | State::Settled(_, Fate::Same | Fate::Changed)) => true,
            Some(State::Dropped | State::Held | State::Settled(_, Fate::Cut(_))) => false,
            Some(State::Edited(edited)) => edited.is_current(),
            Some(State::Split(split, _)) => split.is_current(),
            Some(State::Summarized(summarized)) => !summarized.moves(),
        }
    }

    fn start(&mut self, index: u32, mut node: Node, out: &mut Vec<EventKind>) -> Outcome<()> {
        self.follow(index, &node);
        self.detach(index, &mut node);
        let verdict = self.open(index, &mut node)?;
        let state = match verdict {
            Verdict::Drop => Some(State::Dropped),
            Verdict::Hold => Some(State::Held),
            Verdict::Keep if matches!(node.kind, Kind::Compaction(_)) => Some(State::Compaction),
            _ => None,
        };
        if let Some(state @ (State::Dropped | State::Held)) = state {
            self.nodes.insert(index, state);
            return Ok(());
        }
        self.interrupt(index, out)?;
        self.growing.insert(index);
        let state = match verdict {
            Verdict::Split | Verdict::Enclose => {
                let mut flow = Flow {
                    rule: &mut *self.rule,
                    sink: Sink {
                        indices: &mut self.indices,
                        out,
                    },
                };
                let mut split = Split::new(index, &node);
                if verdict == Verdict::Enclose {
                    self.enclosed.push(index);
                }
                for delta in take_deltas(&mut node) {
                    split.delta(delta, &mut flow)?;
                }
                self.nodes.insert(index, State::Split(split.into(), None));
                return Ok(());
            }
            Verdict::Edit | Verdict::EditArguments => {
                let mut edited = Edited::new(verdict == Verdict::EditArguments);
                node = edited.start(index, node, &mut *self.rule)?;
                Some(State::Edited(edited.into()))
            }
            Verdict::Summarize => {
                let mut summarized = Summarized::default();
                summarized.node(&mut node);
                Some(State::Summarized(summarized))
            }
            _ => state,
        };
        if let Some(state) = state {
            self.nodes.insert(index, state);
        }
        let index = self.indices.announce(index);
        let node = node.into();
        out.push(EventKind::NodeStart { index, node });
        Ok(())
    }

    /// Shows the rule a node that starts.
    fn open(&mut self, index: u32, node: &mut Node) -> Outcome<Verdict> {
        let was_state = node.is_lone_state();
        restate(&mut *self.rule, index, node);
        if was_state && !node.is_lone_state() {
            return Ok(Verdict::Drop);
        }
        let verdict = self.rule.open(index, &Opening::of(node))?;
        Ok(match verdict {
            // It has no words to cut.
            Verdict::Split | Verdict::Enclose if was_state => Verdict::Keep,
            _ => verdict,
        })
    }

    fn delta(&mut self, index: u32, mut delta: Delta, out: &mut Vec<EventKind>) -> Outcome<()> {
        if let Some(State::Dropped | State::Held) = self.nodes.get(&index) {
            return Ok(());
        }
        if let Delta::Sealed { sealed, .. } | Delta::Signature { signature: sealed } = &mut delta
            && !matches!(self.nodes.get(&index), Some(State::Compaction))
            && !self.rule.seal(sealed)
        {
            return Ok(());
        }
        if let Some(State::Split(_, late @ Some(_))) = self.nodes.get_mut(&index) {
            if let Some(late) = late.as_mut().filter(|_| !self.growing.is_empty()) {
                late.deltas.push(delta);
                return Ok(());
            }
            *late = None;
            self.growing.insert(index);
        }
        self.interrupt(index, out)?;
        match self.nodes.get_mut(&index) {
            Some(State::Edited(edited)) => {
                let place = self.indices.of(index);
                return edited.delta(index, delta, &mut *self.rule, &mut |delta| {
                    let index = place;
                    out.push(EventKind::NodeDelta { index, delta });
                });
            }
            Some(State::Summarized(summarized)) => summarized.delta(&mut delta),
            Some(State::Split(split, _)) => {
                let mut flow = Flow {
                    rule: &mut *self.rule,
                    sink: Sink {
                        indices: &mut self.indices,
                        out,
                    },
                };
                return split.delta(delta, &mut flow);
            }
            _ => {}
        }
        let index = self.indices.of(index);
        out.push(EventKind::NodeDelta { index, delta });
        Ok(())
    }

    fn done(&mut self, index: u32, mut node: Node, out: &mut Vec<EventKind>) -> Outcome<()> {
        if let Some(State::Held) = self.nodes.get(&index) {
            self.follow_again(index);
        }
        self.detach(index, &mut node);
        restate(&mut *self.rule, index, &mut node);
        self.growing.remove(&index);
        if let Some(State::Dropped | State::Settled(..)) = self.nodes.get(&index) {
            return Ok(());
        }
        if let Some(State::Held) = self.nodes.get(&index) {
            let shape = node.kind.shape();
            if !self.rule.whole(&mut node)? {
                self.nodes.insert(index, State::Dropped);
                return Ok(());
            }
            self.interrupt(index, out)?;
            let fate = match node.kind.shape() == shape {
                true => Fate::Changed,
                false => Fate::Cut(Places::default()),
            };
            let place = self.indices.announce(index);
            appear(place, node.clone(), out);
            let settled = State::Settled(vec![streamed(place, node)], fate);
            self.nodes.insert(index, settled);
            return Ok(());
        }
        if let Some(State::Split(_, Some(late))) = self.nodes.get_mut(&index)
            && !late.deltas.is_empty()
        {
            late.complete = Some(node);
            return Ok(());
        }
        self.interrupt(index, out)?;
        let place = self.indices.of(index);
        let fate = match self.nodes.get_mut(&index) {
            Some(State::Edited(edited)) => {
                node = edited.close(index, node, &mut *self.rule, &mut |delta| {
                    let index = place;
                    out.push(EventKind::NodeDelta { index, delta });
                })?;
                Some(match edited.changed {
                    true => Fate::Changed,
                    false => Fate::Same,
                })
            }
            Some(State::Summarized(summarized)) => {
                summarized.node(&mut node);
                Some(Fate::Same)
            }
            Some(State::Split(..)) => {
                self.finish_split(index, node, out)?;
                return self.resume(None, out);
            }
            _ => None,
        };
        if let Some(fate) = fate {
            let settled = State::Settled(vec![streamed(place, node.clone())], fate);
            self.nodes.insert(index, settled);
        }
        out.push(EventKind::NodeDone {
            index: place,
            node: node.into(),
        });
        self.resume(None, out)
    }

    /// Ends a node that the rule cuts.
    pub(super) fn finish_split(
        &mut self,
        index: u32,
        node: Node,
        out: &mut Vec<EventKind>,
    ) -> Outcome<()> {
        self.enclosed.retain(|enclosed| *enclosed != index);
        if let Some(State::Split(split, _)) = self.nodes.remove(&index) {
            let mut flow = Flow {
                rule: &mut *self.rule,
                sink: Sink {
                    indices: &mut self.indices,
                    out,
                },
            };
            let (made, places) = split.finish(node, &mut flow)?;
            let fate = places.map_or(Fate::Same, Fate::Cut);
            self.nodes.insert(index, State::Settled(made, fate));
        }
        Ok(())
    }

    /// Adds facts about words that are already complete.
    fn amend(
        &mut self,
        index: u32,
        mut citations: Vec<Citation>,
        mut logprobs: Vec<TokenLogprob>,
        out: &mut Vec<EventKind>,
    ) {
        match self.nodes.get_mut(&index) {
            Some(State::Dropped) => return,
            Some(State::Edited(edited)) if !edited.is_current() => {
                citations.iter_mut().for_each(|found| found.answer = None);
                logprobs.clear();
            }
            Some(State::Settled(made, Fate::Cut(places))) => {
                for mut citation in citations {
                    if let Some(index) = places.relocate(&mut citation) {
                        amend(made, index, vec![citation], out);
                    }
                }
                return;
            }
            Some(State::Settled(made, fate)) => {
                if let Fate::Changed = fate {
                    // Both describe words that the client does not have.
                    citations.iter_mut().for_each(|found| found.answer = None);
                    logprobs.clear();
                }
                for StreamedNode { node, .. } in made {
                    if let Kind::Text(text) = &mut node.kind {
                        text.citations.extend_from_slice(&citations);
                        text.logprobs.extend_from_slice(&logprobs);
                    }
                }
            }
            _ => {}
        }
        out.push(EventKind::NodeAmend {
            index: self.indices.of(index),
            citations,
            logprobs,
        });
    }

    fn finish(&mut self, output: Vec<StreamedNode>) -> Outcome<Vec<StreamedNode>> {
        let mut finished = Vec::with_capacity(output.len());
        // Such a node has no index yet, and a rule tells runs of words apart by it.
        let mut unannounced = u32::MAX;
        for StreamedNode { index, mut node } in output {
            let Some(number) = index else {
                let nodes = self.complete(unannounced, node)?;
                unannounced -= 1;
                let nodes = nodes.into_iter();
                finished.extend(nodes.map(|node| StreamedNode { index, node }));
                continue;
            };
            let is_joined = self.attach(&mut node);
            let before = finished.len();
            match self.nodes.remove(&number) {
                Some(State::Dropped) => {}
                Some(State::Settled(made, _)) => {
                    let msg = node.msg;
                    finished.extend(made.into_iter().map(|mut made| {
                        made.node.msg = msg;
                        made
                    }));
                }
                _ => {
                    self.detach(number, &mut node);
                    restate(&mut *self.rule, number, &mut node);
                    finished.push(streamed(self.indices.of(number), node));
                }
            }
            let made = finished[before..].last();
            self.end_with(made.map(|made| &made.node), is_joined);
        }
        Ok(finished)
    }

    /// Runs the rule on a node that arrived at once.
    fn complete(&mut self, index: u32, mut node: Node) -> Outcome<Vec<Node>> {
        let is_joined = self.attach(&mut node);
        let made = self.change(index, node)?;
        self.end_with(made.last(), is_joined);
        Ok(made)
    }

    fn change(&mut self, index: u32, mut node: Node) -> Outcome<Vec<Node>> {
        match self.open(index, &mut node)? {
            Verdict::Keep => {}
            Verdict::Drop => return Ok(Vec::new()),
            Verdict::Hold => {
                if !self.rule.whole(&mut node)? {
                    return Ok(Vec::new());
                }
            }
            verdict @ (Verdict::Edit | Verdict::EditArguments) => {
                let mut edited = Edited::new(verdict == Verdict::EditArguments);
                node = edited.close(index, node, &mut *self.rule, &mut |_| {})?;
            }
            Verdict::Summarize => Summarized::default().node(&mut node),
            // Nobody can look for a mark in a text that is on disk.
            Verdict::Split | Verdict::Enclose if has_large_words(&mut node) => {}
            Verdict::Split | Verdict::Enclose => {
                let mut flow = Flow {
                    rule: &mut *self.rule,
                    sink: Sink {
                        indices: &mut Indices::default(),
                        out: &mut Vec::new(),
                    },
                };
                let split = Split::new(index, &node);
                let (made, _) = split.finish(node, &mut flow)?;
                return Ok(made.into_iter().map(|made| made.node).collect());
            }
        }
        Ok(vec![node])
    }
}

fn has_large_words(node: &mut Node) -> bool {
    let runs = super::words::runs(&mut node.kind);
    runs.iter().any(|run| payload::has_large_text(run.2))
}

/// Lets the rule change what a node says about itself, in every form that the provider sends.
fn restate(rule: &mut dyn OutputRule, index: u32, node: &mut Node) {
    match &mut node.kind {
        Kind::ToolCall(call) => rule.call(index, call),
        Kind::Reasoning(thought) => {
            thought.sealed.take_if(|sealed| !rule.seal(sealed));
        }
        Kind::Compaction(_) => return,
        _ => {}
    }
    node.signature.take_if(|sealed| !rule.seal(sealed));
}

/// What the layout of a frame depends on.
#[derive(PartialEq)]
struct Outline {
    event: Discriminant<EventKind>,
    node: Option<Shape>,
    delta: Option<(Discriminant<Delta>, Option<ReasoningSurface>)>,
}

impl Outline {
    fn of(kind: &EventKind) -> Self {
        let node = match kind {
            EventKind::NodeStart { node, .. } | EventKind::NodeDone { node, .. } => {
                Some(node.kind.shape())
            }
            _ => None,
        };
        let delta = match kind {
            EventKind::NodeDelta { delta, .. } => {
                let surface = match delta {
                    Delta::Reasoning { surface, .. } | Delta::ReasoningPartDone { surface, .. } => {
                        Some(*surface)
                    }
                    _ => None,
                };
                Some((std::mem::discriminant(delta), surface))
            }
            _ => None,
        };
        Self {
            event: std::mem::discriminant(kind),
            node,
            delta,
        }
    }
}
