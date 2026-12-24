//! Compares what a stream already told about a node with a later telling of the whole node.

use super::events::Place;
use crate::payload;
use crate::urp::{Delta, Kind, Node, Reasoning, ReasoningSurface, ReasoningText};

/// The words of a node at `place`. `part` only matters for a thought.
pub(super) fn words(node: &Node, place: Place, part: u32) -> &str {
    let words = match (&node.kind, place) {
        (Kind::Text(text), Place::Text) => Some(text.text.as_str()),
        (Kind::Refusal(refusal), Place::Refusal) => Some(refusal.text.as_str()),
        (Kind::Reasoning(thought), Place::Thought(surface)) => surface_of(thought, surface)
            .get(part as usize)
            .map(|part| part.text.as_str()),
        (Kind::ToolCall(call), Place::Arguments) => call.arguments.as_deref(),
        (Kind::BuiltinCall(call), Place::Arguments) => call.arguments.as_deref(),
        _ => None,
    };
    words.unwrap_or_default()
}

fn surface_of(thought: &Reasoning, surface: ReasoningSurface) -> &[ReasoningText] {
    match surface {
        ReasoningSurface::Text => &thought.text,
        ReasoningSurface::Summary => &thought.summary,
    }
}

pub(super) fn is_same(held: &str, whole: &str) -> bool {
    // A text on disk that cannot be read counts as another one.
    payload::text_equal(held, whole).unwrap_or(false)
}

/// The end of `whole` that is not in `held` yet.
pub(super) fn rest(held: &str, whole: &str) -> Option<String> {
    whole
        .strip_prefix(held)
        .filter(|rest| !rest.is_empty())
        .map(str::to_owned)
}

/// Like [`rest`]. The client has seen the held words, so they win over different ones.
fn catch_up(held: &str, whole: &mut String) -> Option<String> {
    if !whole.starts_with(held) && !is_same(held, whole) {
        *whole = held.to_owned();
    }
    rest(held, whole)
}

/// The entries that `whole` adds. It gets those of `held` when it has fewer.
fn catch_up_list<T: Clone>(held: &[T], whole: &mut Vec<T>) -> Vec<T> {
    if whole.len() < held.len() {
        *whole = held.to_vec();
    }
    whole[held.len()..].to_vec()
}

/// The deltas that lead from the held node to the complete one, which keeps everything that only
/// the held one knows. `None` when the two are not the same node.
pub(super) fn missing(held: &Node, whole: &mut Node) -> Option<Vec<Delta>> {
    let mut deltas = Vec::new();
    match (&held.kind, &mut whole.kind) {
        (Kind::Text(held), Kind::Text(whole)) => {
            let text = catch_up(&held.text, &mut whole.text).unwrap_or_default();
            let citations = catch_up_list(&held.citations, &mut whole.citations);
            let logprobs = catch_up_list(&held.logprobs, &mut whole.logprobs);
            if !text.is_empty() || !citations.is_empty() || !logprobs.is_empty() {
                deltas.push(Delta::Text {
                    text,
                    logprobs,
                    citations,
                });
            }
        }
        (Kind::Refusal(held), Kind::Refusal(whole)) => {
            deltas.extend(
                catch_up(&held.text, &mut whole.text).map(|text| Delta::Text {
                    text,
                    logprobs: Vec::new(),
                    citations: Vec::new(),
                }),
            );
        }
        (Kind::Reasoning(held), Kind::Reasoning(whole)) => {
            for (surface, held, whole) in [
                (ReasoningSurface::Summary, &held.summary, &mut whole.summary),
                (ReasoningSurface::Text, &held.text, &mut whole.text),
            ] {
                missing_thought(surface, held, whole, &mut deltas);
            }
            if whole.sealed.is_none() {
                whole.sealed.clone_from(&held.sealed);
            } else if whole.sealed != held.sealed {
                deltas.extend(whole.sealed.clone().map(|sealed| Delta::Sealed {
                    sealed,
                    complete: true,
                }));
            }
        }
        (Kind::ToolCall(held), Kind::ToolCall(whole)) => {
            missing_arguments(&held.arguments, &mut whole.arguments, &mut deltas);
        }
        (Kind::BuiltinCall(held), Kind::BuiltinCall(whole)) => {
            missing_arguments(&held.arguments, &mut whole.arguments, &mut deltas);
        }
        (Kind::BuiltinCall(_), Kind::Media(_)) => {}
        (held, whole) if std::mem::discriminant(held) == std::mem::discriminant(whole) => {}
        _ => return None,
    }
    if whole.id.is_none() {
        whole.id.clone_from(&held.id);
    }
    if whole.agent.is_none() {
        whole.agent.clone_from(&held.agent);
    }
    Some(deltas)
}

fn missing_thought(
    surface: ReasoningSurface,
    held: &[ReasoningText],
    whole: &mut Vec<ReasoningText>,
    deltas: &mut Vec<Delta>,
) {
    if let Some(more) = held.get(whole.len()..) {
        whole.extend_from_slice(more);
    }
    for (index, part) in whole.iter_mut().enumerate() {
        let held = held.get(index).map_or("", |part| part.text.as_str());
        deltas.extend(catch_up(held, &mut part.text).map(|text| Delta::Reasoning {
            surface,
            part: index as u32,
            text,
            logprobs: Vec::new(),
        }));
    }
}

fn missing_arguments(held: &Option<String>, whole: &mut Option<String>, deltas: &mut Vec<Delta>) {
    let Some(held) = held else {
        let text = whole.clone().filter(|text| !text.is_empty());
        deltas.extend(text.map(|text| Delta::Arguments { text }));
        return;
    };
    let whole = whole.get_or_insert_default();
    deltas.extend(catch_up(held, whole).map(|text| Delta::Arguments { text }));
}
