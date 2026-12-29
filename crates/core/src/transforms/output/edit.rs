//! Changes the words of a node as they arrive.

use super::words::{
    Surface, Words, delta_for, forget_old_scores, forget_old_words, new_scores_of, runs, scores_of,
    signs_words, words_of,
};
use super::{Outcome, OutputRule};
use crate::urp::{Delta, Kind, Node, Role, TokenLogprob, codec::stream::apply_delta};
use std::collections::BTreeMap;

pub(super) struct Edited {
    /// The node as the client has it by now.
    shown: Node,
    /// Whether the rule wants the arguments of a call, and not the words of the model.
    arguments: bool,
    /// The runs that began, and whether the rule may still hold back an end of them.
    begun: BTreeMap<(Surface, u32), bool>,
    /// How much of the words arrived and went out, which tells whether the rule holds some back.
    arrived: usize,
    sent: usize,
    /// The scores that arrived with words which the rule holds back. They spell out these words, so
    /// they wait, too.
    scores: Vec<TokenLogprob>,
    pub changed: bool,
}

impl Edited {
    pub fn new(arguments: bool) -> Self {
        Self {
            shown: Node::new(Role::Assistant, Kind::Empty),
            arguments,
            begun: BTreeMap::new(),
            arrived: 0,
            sent: 0,
            scores: Vec::new(),
            changed: false,
        }
    }

    /// Whether the client has the words of the provider, all of them.
    pub fn is_current(&self) -> bool {
        !self.changed && self.arrived == self.sent
    }

    fn takes(&self, surface: Surface) -> bool {
        (surface == Surface::Arguments) == self.arguments
    }

    /// Changes the words that a node starts with.
    pub fn start(
        &mut self,
        index: u32,
        mut node: Node,
        rule: &mut dyn OutputRule,
    ) -> Outcome<Node> {
        for (surface, part, text) in runs(&mut node.kind) {
            if self.takes(surface) && !text.is_empty() {
                self.arrived += text.len();
                self.changed |= rule.words(at(index, surface, part), text)?;
                self.sent += text.len();
                self.begun.insert((surface, part), true);
            }
        }
        if self.changed {
            forget_old_words(&mut node);
        } else if !self.is_current()
            && let Some(scores) = scores_of(&mut node.kind)
        {
            self.scores = std::mem::take(scores);
        }
        self.shown = node.clone();
        Ok(node)
    }

    /// Sends what the client gets for this delta, which can be nothing for now.
    pub fn delta(
        &mut self,
        index: u32,
        mut delta: Delta,
        rule: &mut dyn OutputRule,
        send: &mut dyn FnMut(Delta),
    ) -> Outcome<()> {
        if self.changed && signs_words(&self.shown, &delta) {
            return Ok(());
        }
        if let Delta::ReasoningPartDone { surface, part } = delta {
            self.end(index, (Surface::of(surface), part), rule, send)?;
        }
        let is_refusal = matches!(self.shown.kind, Kind::Refusal(_));
        let words = words_of(&mut delta, is_refusal);
        let words = words.filter(|(surface, _, text)| self.takes(*surface) && !text.is_empty());
        let mut is_empty = false;
        if let Some((surface, part, text)) = words {
            if !self.begun.contains_key(&(surface, part)) {
                self.end_parts(index, surface, rule, send)?;
            }
            self.arrived += text.len();
            self.changed |= rule.words(at(index, surface, part), text)?;
            self.sent += text.len();
            is_empty = text.is_empty();
            self.begun.insert((surface, part), true);
        }
        self.settle_scores(&mut delta);
        if is_empty && !has_citations(&delta) {
            return Ok(());
        }
        apply_delta(&mut self.shown, &delta);
        send(delta);
        Ok(())
    }

    /// Lets scores out together with their words. None fit once the client has other words.
    fn settle_scores(&mut self, delta: &mut Delta) {
        if self.changed {
            self.scores.clear();
            return forget_old_scores(delta);
        }
        let is_current = self.is_current();
        if let Some(scores) = new_scores_of(delta) {
            self.scores.append(scores);
            if is_current {
                std::mem::swap(scores, &mut self.scores);
            }
        }
    }

    /// Ends the parts of a surface, because the provider went on to another one. The client would
    /// otherwise get their last words after those of the new part.
    fn end_parts(
        &mut self,
        index: u32,
        surface: Surface,
        rule: &mut dyn OutputRule,
        send: &mut dyn FnMut(Delta),
    ) -> Outcome<()> {
        let is_open =
            |(run, open): (&(Surface, u32), &bool)| (*open && run.0 == surface).then_some(*run);
        while let Some(run) = self.begun.iter().find_map(is_open) {
            self.end(index, run, rule, send)?;
        }
        Ok(())
    }

    /// Sends what the rule held back of a run that is complete.
    fn end(
        &mut self,
        index: u32,
        run: (Surface, u32),
        rule: &mut dyn OutputRule,
        send: &mut dyn FnMut(Delta),
    ) -> Outcome<()> {
        let Some(open) = self.begun.get_mut(&run) else {
            return Ok(());
        };
        if !std::mem::take(open) {
            return Ok(());
        }
        let (surface, part) = run;
        let mut rest = String::new();
        self.changed |= rule.rest(at(index, surface, part), &mut rest)?;
        if !rest.is_empty() {
            self.sent += rest.len();
            let mut delta = delta_for(surface, part, rest);
            self.settle_scores(&mut delta);
            apply_delta(&mut self.shown, &delta);
            send(delta);
        }
        Ok(())
    }

    /// Ends the node, after the words that still follow. The words that the client already has win
    /// over those that the provider repeats.
    pub fn close(
        &mut self,
        index: u32,
        mut node: Node,
        rule: &mut dyn OutputRule,
        send: &mut dyn FnMut(Delta),
    ) -> Outcome<Node> {
        let runs_begun: Vec<_> = self.begun.keys().copied().collect();
        for run in runs_begun {
            self.end(index, run, rule, send)?;
        }
        let arguments = self.arguments;
        let mut shown = runs(&mut self.shown.kind);
        for (surface, part, text) in runs(&mut node.kind) {
            if (surface == Surface::Arguments) != arguments {
                continue;
            }
            if self.begun.contains_key(&(surface, part)) {
                let known = shown
                    .iter_mut()
                    .find(|run| (run.0, run.1) == (surface, part));
                *text = known.map(|run| std::mem::take(run.2)).unwrap_or_default();
            } else {
                self.changed |= rule.words(at(index, surface, part), text)?;
                self.changed |= rule.rest(at(index, surface, part), text)?;
            }
        }
        if self.changed {
            forget_old_words(&mut node);
        }
        Ok(node)
    }
}

fn at(node: u32, surface: Surface, part: u32) -> Words {
    Words {
        node,
        surface,
        part,
    }
}

fn has_citations(delta: &Delta) -> bool {
    matches!(delta, Delta::Text { citations, .. } if !citations.is_empty())
}
