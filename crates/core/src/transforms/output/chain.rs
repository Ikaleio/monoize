//! Keeps [`Reasoning::continues`] true. A thought cannot go on with one that the rule dropped or
//! turned into something else.
//!
//! [`Reasoning::continues`]: crate::urp::Reasoning::continues

use super::step::{OutputStep, State};
use crate::urp::{Kind, Node};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Chain {
    /// The last node of the stream that started.
    last: Option<u32>,
    /// The node before each thought of the stream that says it continues one.
    before: HashMap<u32, u32>,
    /// Those of them that lost the thought before them.
    loose: HashSet<u32>,
    /// Whether the output so far ends with a thought that the next node can go on with.
    is_open: bool,
}

impl OutputStep {
    /// Notes a node that starts, before the rule sees it.
    pub(super) fn follow(&mut self, index: u32, node: &Node) {
        let last = self.chain.last.replace(index);
        if continues(node) {
            self.chain.before.extend(last.map(|last| (index, last)));
            if !self.goes_on(index) {
                self.chain.loose.insert(index);
            }
        }
    }

    /// Decides again about a node that the client has not seen yet, because the thought before it
    /// can be complete by now.
    pub(super) fn follow_again(&mut self, index: u32) {
        if self.goes_on(index) {
            self.chain.loose.remove(&index);
        }
    }

    fn goes_on(&self, index: u32) -> bool {
        let before = self.chain.before.get(&index);
        before.is_some_and(|before| self.leaves_thought(*before))
    }

    fn leaves_thought(&self, index: u32) -> bool {
        match self.nodes.get(&index) {
            Some(State::Dropped) => self.goes_on(index),
            // Nobody knows yet what becomes of it.
            Some(State::Held | State::Split(..)) => false,
            Some(State::Settled(made, _)) => match made.last() {
                Some(made) => is_thought(&made.node),
                None => self.goes_on(index),
            },
            _ => true,
        }
    }

    /// Changes a thought of the stream that lost the one before it.
    pub(super) fn detach(&self, index: u32, node: &mut Node) {
        if self.chain.loose.contains(&index) {
            set_apart(node);
        }
    }

    /// Changes a node that arrived at once if the output does not end with its thought. Returns
    /// whether it goes on with an earlier one, for [`OutputStep::end_with`].
    pub(super) fn attach(&self, node: &mut Node) -> bool {
        let is_joined = continues(node) && self.chain.is_open;
        if !is_joined {
            set_apart(node);
        }
        is_joined
    }

    /// Notes the last node that a node of the provider became.
    pub(super) fn end_with(&mut self, made: Option<&Node>, is_joined: bool) {
        self.chain.is_open = made.map_or(is_joined, is_thought);
    }
}

fn is_thought(node: &Node) -> bool {
    matches!(node.kind, Kind::Reasoning(_))
}

fn continues(node: &Node) -> bool {
    matches!(&node.kind, Kind::Reasoning(thought) if thought.continues)
}

fn set_apart(node: &mut Node) {
    if let Kind::Reasoning(thought) = &mut node.kind {
        thought.continues = false;
    }
}
