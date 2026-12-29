//! Replaces texts in words that arrive in pieces.
//!
//! Only an end that could still become a match waits for the next piece. So a stream goes on at once
//! where nothing begins, and a key is replaced as soon as it is long enough, before it ends.

use monoize_core::transforms::output::Surface;
use serde::Deserialize;

/// What to find, and what to write in its place.
#[derive(Deserialize)]
pub struct Rule {
    find: String,
    with: String,
    /// Present when `find` only begins the text to replace.
    key: Option<Key>,
}

/// A key goes on after its start with letters, digits, `-` and `_`.
#[derive(Deserialize)]
struct Key {
    /// How many of them show that it is one.
    min: usize,
    /// Whether to replace it in the arguments of calls, too.
    arguments: bool,
}

enum Match {
    No,
    /// The words end before it is clear.
    Open,
    /// The number of bytes to replace. A key can go on behind them.
    Found(usize),
}

impl Rule {
    fn covers(&self, surface: Surface) -> bool {
        match (&self.key, surface) {
            (None, surface) => surface == Surface::Answer,
            (Some(key), Surface::Arguments) => key.arguments,
            (Some(_), _) => true,
        }
    }

    fn test(&self, rest: &str, is_in_word: bool) -> Match {
        let Some(after) = rest.strip_prefix(&*self.find) else {
            return match self.find.starts_with(rest) && !self.is_barred(is_in_word) {
                true => Match::Open,
                false => Match::No,
            };
        };
        let Some(key) = &self.key else {
            return Match::Found(self.find.len());
        };
        let length = after.bytes().take(key.min).take_while(is_key_byte).count();
        if self.is_barred(is_in_word) || (length < key.min && length < after.len()) {
            Match::No
        } else if length < key.min {
            Match::Open
        } else {
            Match::Found(self.find.len() + length)
        }
    }

    /// No key begins inside of a word, such as `sk-` in `risk-averse`.
    fn is_barred(&self, is_in_word: bool) -> bool {
        is_in_word
            && self.key.is_some()
            && self.find.starts_with(|c: char| c.is_ascii_alphanumeric())
    }
}

fn is_key_byte(byte: &u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
}

/// How far a run of words was read.
#[derive(Default)]
pub struct Place {
    /// An end that could still become a match.
    held: String,
    /// Whether a key was replaced last. The rest of it is left out.
    is_in_key: bool,
    /// Whether a letter or digit was read last.
    is_in_word: bool,
    /// How many characters of an escape in JSON are still to come. The `n` of `\n` is no word.
    escape: u8,
}

impl Place {
    pub fn is_held(&self) -> bool {
        !self.held.is_empty()
    }

    fn pass(&mut self, read: char, surface: Surface) {
        let is_escaped = self.escape > 0;
        self.escape = match read {
            'u' if is_escaped => 4,
            _ if is_escaped => self.escape - 1,
            '\\' if surface == Surface::Arguments => 1,
            _ => 0,
        };
        self.is_in_word = read.is_ascii_alphanumeric() && !is_escaped;
    }
}

pub struct Replacer(Vec<Rule>);

impl Replacer {
    pub fn new(mut rules: Vec<Rule>) -> Self {
        rules.retain(|rule| !rule.find.is_empty());
        // The longest text wins where several begin at one place.
        rules.sort_by_key(|rule| std::cmp::Reverse((rule.find.len(), rule.key.is_some())));
        Self(rules)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn covers(&self, surface: Surface) -> bool {
        self.0.iter().any(|rule| rule.covers(surface))
    }

    /// Replaces in the next words of a run. An end that could still become a match stays in
    /// `place`, unless nothing follows. Returns whether anything was replaced.
    pub fn apply(
        &self,
        surface: Surface,
        place: &mut Place,
        chunk: &mut String,
        is_last: bool,
    ) -> bool {
        if !self.covers(surface) {
            return false;
        }
        let mut words = std::mem::take(&mut place.held);
        words.push_str(chunk);
        chunk.clear();
        let mut replaced = false;
        let mut rest = words.as_str();
        loop {
            if place.is_in_key {
                let left =
                    rest.trim_start_matches(|c: char| c.is_ascii() && is_key_byte(&(c as u8)));
                replaced |= left.len() < rest.len();
                rest = left;
                place.is_in_key = rest.is_empty();
            }
            let Some(first) = rest.chars().next() else {
                return replaced;
            };
            let mut found = None;
            for rule in self.0.iter().filter(|rule| rule.covers(surface)) {
                match rule.test(rest, place.is_in_word) {
                    Match::Open if !is_last => {
                        place.held.push_str(rest);
                        return replaced;
                    }
                    Match::Found(length) if found.is_none() => found = Some((rule, length)),
                    _ => {}
                }
            }
            let Some((rule, length)) = found else {
                chunk.push(first);
                place.pass(first, surface);
                rest = &rest[first.len_utf8()..];
                continue;
            };
            chunk.push_str(&rule.with);
            replaced = true;
            place.is_in_key = rule.key.is_some();
            place.is_in_word = rest[..length].ends_with(|c: char| c.is_ascii_alphanumeric());
            rest = &rest[length..];
        }
    }
}
