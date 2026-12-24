//! Keeps an enclosed thought apart from the nodes that grow beside it, see [`Verdict::Enclose`].
//!
//! [`Verdict::Enclose`]: super::Verdict::Enclose

use super::Outcome;
use super::split::{Flow, Sink};
use super::step::{OutputStep, State};
use crate::urp::{Delta, EventKind, MessageId, Node};

/// What came of a thought after another node interrupted it.
#[derive(Default)]
pub(super) struct Late {
    pub deltas: Vec<Delta>,
    pub complete: Option<Node>,
}

impl OutputStep {
    /// Ends the open thoughts, because the node `by` goes on.
    pub(super) fn interrupt(&mut self, by: u32, out: &mut Vec<EventKind>) -> Outcome<()> {
        for index in self.enclosed.iter().filter(|index| **index != by) {
            let Some(State::Split(split, late @ None)) = self.nodes.get_mut(index) else {
                continue;
            };
            split.pause(&mut Flow {
                rule: &mut *self.rule,
                sink: Sink {
                    indices: &mut self.indices,
                    out,
                },
            })?;
            *late = Some(Box::default());
            self.growing.remove(index);
        }
        Ok(())
    }

    /// Lets the interrupted thoughts go on once no other node is open, or when `closing`, the
    /// message around them, ends.
    pub(super) fn resume(
        &mut self,
        closing: Option<MessageId>,
        out: &mut Vec<EventKind>,
    ) -> Outcome<()> {
        for index in self.enclosed.clone() {
            let Some(State::Split(split, late)) = self.nodes.get_mut(&index) else {
                continue;
            };
            let ends = closing.is_some() && split.message() == closing;
            if !self.growing.is_empty() && !ends {
                continue;
            }
            let waits = |late: &mut Box<Late>| !late.deltas.is_empty() || late.complete.is_some();
            let Some(late) = late.take_if(waits) else {
                continue;
            };
            let mut flow = Flow {
                rule: &mut *self.rule,
                sink: Sink {
                    indices: &mut self.indices,
                    out,
                },
            };
            for delta in late.deltas {
                split.delta(delta, &mut flow)?;
            }
            match late.complete {
                Some(node) => self.finish_split(index, node, out)?,
                None => {
                    self.growing.insert(index);
                }
            }
        }
        Ok(())
    }
}
