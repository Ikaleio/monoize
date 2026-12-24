//! Shows raw reasoning as a summary.

use crate::urp::{Delta, Kind, Node, ReasoningSurface};

/// The parts of a thought in the order in which they arrived. All of them become parts of the
/// summary, in this order.
#[derive(Default)]
pub(super) struct Summarized {
    parts: Vec<(ReasoningSurface, u32)>,
}

impl Summarized {
    fn place(&mut self, surface: ReasoningSurface, part: u32) -> u32 {
        let known = self.parts.iter().position(|at| *at == (surface, part));
        let place = known.unwrap_or_else(|| {
            self.parts.push((surface, part));
            self.parts.len() - 1
        });
        place as u32
    }

    /// Whether some part is raw reasoning.
    pub fn moves(&self) -> bool {
        let raw = |(surface, _): &(ReasoningSurface, u32)| *surface == ReasoningSurface::Text;
        self.parts.iter().any(raw)
    }

    pub fn delta(&mut self, delta: &mut Delta) {
        if let Delta::Reasoning { surface, part, .. } | Delta::ReasoningPartDone { surface, part } =
            delta
        {
            *part = self.place(*surface, *part);
            *surface = ReasoningSurface::Summary;
        }
    }

    /// Changes a node at its start or its end.
    pub fn node(&mut self, node: &mut Node) {
        let Kind::Reasoning(thought) = &mut node.kind else {
            return;
        };
        let raw = std::mem::take(&mut thought.text);
        let summary = std::mem::take(&mut thought.summary);
        thought.summary_is_thinking |= !raw.is_empty();
        let mut moved = Vec::with_capacity(summary.len() + raw.len());
        for (part, text) in (0..).zip(summary) {
            moved.push((self.place(ReasoningSurface::Summary, part), text));
        }
        for (part, mut text) in (0..).zip(raw) {
            // The part object says that its text is raw.
            text.native = None;
            moved.push((self.place(ReasoningSurface::Text, part), text));
        }
        moved.sort_by_key(|(place, _)| *place);
        thought.summary = moved.into_iter().map(|(_, text)| text).collect();
    }
}
