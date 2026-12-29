//! Thoughts that stand in the text between two tags, such as `<think>`.

use crate::transforms::TransformError;
use crate::transforms::output::{Opening, OutputRule, Pieces, Surface, Verdict, Words};
use crate::urp::Role;
use std::collections::HashMap;

type Outcome<T> = Result<T, TransformError>;

pub(super) struct Tags {
    open: String,
    close: String,
}

impl Tags {
    pub fn new(name: &str) -> Self {
        Self {
            open: format!("<{name}>"),
            close: format!("</{name}>"),
        }
    }

    /// Cuts a complete text at its tags. `None` when it has none.
    pub fn cut(&self, text: &str) -> Option<Pieces> {
        if !text.contains(self.open.as_str()) {
            return None;
        }
        let mut pieces = Pieces::default();
        let mut reading = Reading::default();
        reading.push(self, text, &mut pieces);
        reading.end(&mut pieces);
        Some(pieces)
    }
}

/// Turns the tagged parts of the answer into thoughts.
pub(super) struct ReadThoughts {
    tags: Tags,
    runs: HashMap<u32, Reading>,
}

#[derive(Default)]
struct Reading {
    in_thought: bool,
    /// An end that can be the start of the next tag.
    held: String,
}

impl ReadThoughts {
    pub fn new(tag: &str) -> Self {
        Self {
            tags: Tags::new(tag),
            runs: HashMap::new(),
        }
    }
}

impl Reading {
    fn push(&mut self, tags: &Tags, chunk: &str, pieces: &mut Pieces) {
        let mut words = std::mem::take(&mut self.held);
        words.push_str(chunk);
        loop {
            let tag = match self.in_thought {
                true => &tags.close,
                false => &tags.open,
            };
            let Some(start) = words.find(tag.as_str()) else {
                self.held = words.split_off(words.len() - undecided(&words, tag));
                break;
            };
            let rest = words.split_off(start + tag.len());
            words.truncate(start);
            self.put(words, pieces);
            pieces.leave_out(tag);
            self.in_thought = !self.in_thought;
            words = rest;
        }
        self.put(words, pieces);
    }

    fn end(&mut self, pieces: &mut Pieces) {
        let held = std::mem::take(&mut self.held);
        self.put(held, pieces);
    }

    fn put(&self, words: String, pieces: &mut Pieces) {
        match self.in_thought {
            true => pieces.thought(words),
            false => pieces.text(words),
        }
    }
}

impl OutputRule for ReadThoughts {
    fn open(&mut self, _: u32, opening: &Opening<'_>) -> Outcome<Verdict> {
        Ok(match (opening.kind, opening.role) {
            ("text", Role::Assistant) => Verdict::Split,
            _ => Verdict::Keep,
        })
    }

    fn split(&mut self, at: Words, chunk: String, pieces: &mut Pieces) -> Outcome<()> {
        let run = self.runs.entry(at.node).or_default();
        // Most chunks have no part of a tag.
        if run.held.is_empty() && !chunk.contains('<') {
            run.put(chunk, pieces);
        } else {
            run.push(&self.tags, &chunk, pieces);
        }
        Ok(())
    }

    fn split_rest(&mut self, node: u32, pieces: &mut Pieces) -> Outcome<()> {
        if let Some(mut run) = self.runs.remove(&node) {
            run.end(pieces);
        }
        Ok(())
    }
}

/// How many bytes at the end of `words` can be the start of `tag`.
fn undecided(words: &str, tag: &str) -> usize {
    let longest = tag.len().min(words.len() + 1);
    (1..longest)
        .rev()
        .find(|length| tag.is_char_boundary(*length) && words.ends_with(&tag[..*length]))
        .unwrap_or(0)
}

/// Writes thoughts into the text of the answer, for a client that only reads text.
pub(super) struct WriteThoughts {
    tags: Tags,
    runs: HashMap<u32, Writing>,
}

#[derive(Default)]
struct Writing {
    is_open: bool,
    /// The run whose words the client gets, which is the first one that has any.
    surface: Option<(Surface, u32)>,
}

impl WriteThoughts {
    pub fn new(tag: &str) -> Self {
        Self {
            tags: Tags::new(tag),
            runs: HashMap::new(),
        }
    }
}

impl OutputRule for WriteThoughts {
    fn open(&mut self, _: u32, opening: &Opening<'_>) -> Outcome<Verdict> {
        Ok(match opening.kind {
            "reasoning" => Verdict::Enclose,
            _ => Verdict::Keep,
        })
    }

    fn split(&mut self, at: Words, chunk: String, pieces: &mut Pieces) -> Outcome<()> {
        let run = self.runs.entry(at.node).or_default();
        // The summary of a thought repeats its raw text.
        if run
            .surface
            .is_some_and(|(surface, _)| surface != at.surface)
        {
            return Ok(());
        }
        if !std::mem::replace(&mut run.is_open, true) {
            pieces.add(&self.tags.open);
        }
        let last = run.surface.replace((at.surface, at.part));
        if last.is_some_and(|(_, part)| part != at.part) {
            pieces.add("\n\n");
        }
        pieces.add(&chunk);
        Ok(())
    }

    fn split_rest(&mut self, node: u32, pieces: &mut Pieces) -> Outcome<()> {
        if let Some(run) = self.runs.get_mut(&node)
            && std::mem::take(&mut run.is_open)
        {
            pieces.add(&self.tags.close);
            pieces.end();
        }
        Ok(())
    }
}
