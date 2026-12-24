//! The runs of words in a node, and what the provider computed from them.

use crate::urp::{
    Delta, EventKind, Kind, Node, Reasoning, ReasoningSurface, TokenLogprob,
    codec::stream::take_deltas,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Surface {
    Answer,
    Refusal,
    Reasoning,
    Summary,
    Arguments,
}

impl Surface {
    pub(super) fn of(surface: ReasoningSurface) -> Self {
        match surface {
            ReasoningSurface::Text => Self::Reasoning,
            ReasoningSurface::Summary => Self::Summary,
        }
    }
}

/// One run of words that belong together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Words {
    pub node: u32,
    pub surface: Surface,
    /// The part of a reasoning node.
    pub part: u32,
}

/// The runs in the order in which a client reads them.
pub(super) fn runs(kind: &mut Kind) -> Vec<(Surface, u32, &mut String)> {
    match kind {
        Kind::Text(text) => vec![(Surface::Answer, 0, &mut text.text)],
        Kind::Refusal(refusal) => vec![(Surface::Refusal, 0, &mut refusal.text)],
        Kind::Reasoning(Reasoning { summary, text, .. }) => {
            let summary = (0..)
                .zip(summary)
                .map(|(n, part)| (Surface::Summary, n, part));
            let text = (0..)
                .zip(text)
                .map(|(n, part)| (Surface::Reasoning, n, part));
            summary
                .chain(text)
                .map(|(surface, n, part)| (surface, n, &mut part.text))
                .collect()
        }
        Kind::ToolCall(call) => {
            let arguments = call.arguments.as_mut();
            arguments
                .map(|text| (Surface::Arguments, 0, text))
                .into_iter()
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Changes the words of a complete node. `change` returns whether they read differently now.
pub fn rewrite<E>(
    node: &mut Node,
    mut change: impl FnMut(Surface, &mut String) -> Result<bool, E>,
) -> Result<(), E> {
    let mut changed = false;
    for (surface, _, text) in runs(&mut node.kind) {
        changed |= change(surface, text)?;
    }
    if changed {
        forget_old_words(node);
    }
    Ok(())
}

/// The scores of the tokens in a node.
pub(super) fn scores_of(kind: &mut Kind) -> Option<&mut Vec<TokenLogprob>> {
    match kind {
        Kind::Text(text) => Some(&mut text.logprobs),
        Kind::Refusal(refusal) => Some(&mut refusal.logprobs),
        Kind::Reasoning(reasoning) => Some(&mut reasoning.logprobs),
        _ => None,
    }
}

pub(super) fn new_scores_of(delta: &mut Delta) -> Option<&mut Vec<TokenLogprob>> {
    match delta {
        Delta::Text { logprobs, .. } | Delta::Reasoning { logprobs, .. } => Some(logprobs),
        _ => None,
    }
}

pub(super) fn words_of(delta: &mut Delta, is_refusal: bool) -> Option<(Surface, u32, &mut String)> {
    match delta {
        Delta::Text { text, .. } => {
            let surface = match is_refusal {
                true => Surface::Refusal,
                false => Surface::Answer,
            };
            Some((surface, 0, text))
        }
        Delta::Reasoning {
            surface,
            part,
            text,
            ..
        } => Some((Surface::of(*surface), *part, text)),
        Delta::Arguments { text } => Some((Surface::Arguments, 0, text)),
        _ => None,
    }
}

pub(super) fn delta_for(surface: Surface, part: u32, text: String) -> Delta {
    let reasoning = |surface, text| Delta::Reasoning {
        surface,
        part,
        text,
        logprobs: Vec::new(),
    };
    match surface {
        Surface::Answer | Surface::Refusal => Delta::Text {
            text,
            logprobs: Vec::new(),
            citations: Vec::new(),
        },
        Surface::Reasoning => reasoning(ReasoningSurface::Text, text),
        Surface::Summary => reasoning(ReasoningSurface::Summary, text),
        Surface::Arguments => Delta::Arguments { text },
    }
}

/// The events of a node that the client gets at once.
pub(super) fn appear(index: u32, node: Node, out: &mut Vec<EventKind>) {
    let mut start = node.clone();
    let deltas = take_deltas(&mut start);
    out.push(EventKind::NodeStart {
        index,
        node: start.into(),
    });
    let deltas = deltas.into_iter();
    out.extend(deltas.map(|delta| EventKind::NodeDelta { index, delta }));
    out.push(EventKind::NodeDone {
        index,
        node: node.into(),
    });
}

/// Whether the provider checks the seal in `delta` against the words of the node when the client
/// sends them back. With other words, the seal would make it reject the request.
pub(super) fn signs_words(node: &Node, delta: &Delta) -> bool {
    match (&node.kind, delta) {
        (Kind::Text(_), Delta::Signature { .. }) => true,
        (Kind::Reasoning(reasoning), Delta::Sealed { .. }) => reasoning.summary_is_thinking,
        _ => false,
    }
}

/// Drops what the provider computed from words that are not there any more, see [`signs_words`].
pub(super) fn forget_old_words(node: &mut Node) {
    match &mut node.kind {
        Kind::Text(text) => {
            text.logprobs.clear();
            text.citations
                .iter_mut()
                .for_each(|found| found.answer = None);
            node.signature = None;
        }
        Kind::Refusal(refusal) => refusal.logprobs.clear(),
        Kind::Reasoning(reasoning) => {
            reasoning.logprobs.clear();
            if reasoning.summary_is_thinking {
                reasoning.sealed = None;
            }
        }
        _ => {}
    }
}

pub(super) fn forget_old_scores(delta: &mut Delta) {
    match delta {
        Delta::Text {
            logprobs,
            citations,
            ..
        } => {
            logprobs.clear();
            citations.iter_mut().for_each(|found| found.answer = None);
        }
        Delta::Reasoning { logprobs, .. } => logprobs.clear(),
        _ => {}
    }
}
