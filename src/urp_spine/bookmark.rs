//! Skips the items of an input that the previous request of a conversation already had.
//!
//! A client without `previous_response_id` sends the whole conversation again in every turn. A
//! bookmark knows by their hash the bytes that the input began with, turn by turn, and keeps what
//! was made of them.

use super::cache;
use crate::keyed_hash::{self, Digest, digest_bytes};
use serde::Deserialize;
use serde_json::Value;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

/// A client may still change its last items in the next turn, for example to move a cache marker.
const LOOSE_ITEMS: usize = 3;
/// A shorter input is not worth a bookmark.
const MIN_ITEMS: usize = 8;
/// A longer body takes a parser that keeps less of it in memory.
pub(crate) const MAX_TEXT: usize = 32 * 1024 * 1024;
const MARKER: &[u8] = b"~monoize-spool:";

/// Where the stable part of a turn ended.
#[derive(Clone)]
struct Cut<T> {
    /// The length of the input up to here, and the hash of all of it.
    len: usize,
    hash: Digest,
    made: T,
    /// The memory that `made` takes.
    bytes: usize,
}

/// The turns of a conversation. A branch keeps those before it leaves the others.
pub(crate) struct Bookmark<T> {
    cuts: Vec<Cut<T>>,
}

impl<T> Bookmark<T> {
    /// The cuts that `input` begins with.
    fn shared(&self, input: &[u8]) -> &[Cut<T>] {
        let mut hasher = keyed_hash::hasher();
        let mut at = 0;
        let same = self.cuts.iter().take_while(|cut| {
            let Some(part) = input.get(at..cut.len) else {
                return false;
            };
            hasher.update(part);
            at = cut.len;
            keyed_hash::digest(&hasher) == cut.hash
        });
        &self.cuts[..same.count()]
    }
}

/// How a request continues what earlier turns made.
pub(crate) struct Lead<T> {
    key: Digest,
    known: Vec<Cut<T>>,
    /// How many of the new items the client will hardly change.
    pub(crate) stable: usize,
    /// The end of the last one of them.
    len: usize,
    hash: Digest,
}

impl<T: Clone + Send + Sync + 'static> Lead<T> {
    /// Whether the body lacks items, which are then in [`Self::known`].
    pub(crate) fn continues(&self) -> bool {
        !self.known.is_empty()
    }

    /// What the earlier turns made, in their order.
    pub(crate) fn known(&mut self) -> impl DoubleEndedIterator<Item = &mut T> {
        self.known.iter_mut().map(|cut| &mut cut.made)
    }

    /// The length of the stable items in the text.
    pub(crate) fn added(&self) -> usize {
        self.len - self.known.last().map_or(0, |cut| cut.len)
    }

    /// Leaves what was `made` of the stable items to the next turn. It takes `bytes` of memory.
    pub(crate) fn store(self, made: T, bytes: usize) {
        let mut cuts = self.known;
        cuts.push(Cut {
            len: self.len,
            hash: self.hash,
            made,
            bytes,
        });
        let bytes = cuts.iter().map(|cut| size_of::<Cut<T>>() + cut.bytes).sum();
        cache::store(self.key, Arc::new(Bookmark { cuts }), bytes);
    }
}

/// A body whose `input` only holds the items that no earlier turn had.
pub(crate) struct Parsed<T> {
    pub(crate) body: Value,
    /// Where each of the items stands in the text.
    pub(crate) places: Vec<Range<usize>>,
    /// `None` for a request that has nothing to do with bookmarks. Its body is complete.
    pub(crate) lead: Option<Lead<T>>,
}

/// Parses a body in memory. `text_from` gives its text from a position on, if that is UTF-8. `scope`
/// tells the conversations of one client from those of the others. `None` leaves the body to a
/// parser that can say what is wrong with it, or that knows spool markers.
pub(crate) fn parse<'a, T: Clone + Send + Sync + 'static>(
    raw: &'a [u8],
    text_from: impl Fn(usize) -> Option<&'a str>,
    scope: &Digest,
    name: &'static str,
) -> Option<Parsed<T>> {
    let start = input_start(raw)?;
    let mut key = keyed_hash::hasher();
    key.update(scope);
    key.update(&raw[start..opening_end(raw, start)]);
    let key = keyed_hash::digest(&key);
    let bookmark = cache::lookup::<Bookmark<T>>(&key);
    let shared = bookmark.as_ref().map(|it| it.shared(&raw[start..]));
    let shared = shared.unwrap_or_default();
    let has_marker = |bytes: &[u8]| memchr::memmem::find(bytes, MARKER).is_some();
    for count in (0..=shared.len()).rev() {
        let known = &shared[..count];
        let from = match known.last() {
            // The conversation can also end here.
            Some(cut) => match punct(raw, start + cut.len, b',') {
                Some(from) => from,
                None => continue,
            },
            None => start,
        };
        // The known bytes hold no marker, but one could reach into them from either side.
        let edge = |at: usize| at.saturating_sub(2 * MARKER.len());
        if has_marker(&raw[..(start + MARKER.len()).min(raw.len())])
            || has_marker(&raw[edge(from)..])
        {
            return None;
        }
        let Items {
            values,
            places,
            end,
        } = Items::read(text_from(from)?, from)?;
        let is_long = values.len() >= if count == 0 { MIN_ITEMS } else { LOOSE_ITEMS };
        let mut body = parse_controls(raw, start, end)?;
        let suits = is_long
            && body.get("model").is_some_and(Value::is_string)
            && body.get("previous_response_id").is_none_or(Value::is_null);
        if count > 0 && !suits {
            continue;
        }
        body["input"] = Value::Array(values);
        let lead = suits.then(|| {
            cache::record(name, count > 0);
            let stable = places.len() - LOOSE_ITEMS;
            let end = match stable.checked_sub(1) {
                Some(last) => places[last].end,
                None => start + known.last().map_or(0, |cut| cut.len),
            };
            Lead {
                key,
                known: known.to_vec(),
                stable,
                len: end - start,
                hash: digest_bytes(&raw[start..end]),
            }
        });
        return Some(Parsed { body, places, lead });
    }
    None
}

/// The items from some place to the end of the list.
struct Items {
    values: Vec<Value>,
    places: Vec<Range<usize>>,
    /// Behind the closing bracket.
    end: usize,
}

impl Items {
    /// Reads `text`, which begins at `base`. Parsing each item on its own tells where it stands
    /// without a second look at the text.
    fn read(text: &str, base: usize) -> Option<Self> {
        let raw = text.as_bytes();
        let mut values = Vec::new();
        let mut places = Vec::new();
        let mut pos = blank_end(raw, 0);
        if raw.get(pos) == Some(&b']') {
            let end = base + pos + 1;
            return Some(Self {
                values,
                places,
                end,
            });
        }
        loop {
            let mut items = serde_json::Deserializer::from_str(&text[pos..]).into_iter::<Value>();
            values.push(items.next()?.ok()?);
            let end = pos + items.byte_offset();
            places.push(base + pos..base + end);
            pos = blank_end(raw, end);
            match raw.get(pos)? {
                b',' => pos = blank_end(raw, pos + 1),
                b']' => {
                    let end = base + pos + 1;
                    return Some(Self {
                        values,
                        places,
                        end,
                    });
                }
                _ => return None,
            }
        }
    }
}

/// The body with an empty `input`, whose items stand between `start` and the bracket before `end`.
fn parse_controls(raw: &[u8], start: usize, end: usize) -> Option<Value> {
    // Reject duplicate top-level input keys, including escaped spellings.
    let mut pos = end;
    while let Some(next) = punct(raw, pos, b',') {
        let (key, value) = field(raw, next)?;
        if key == "input" {
            return None;
        }
        pos = skip(raw, value)?;
    }
    punct(raw, pos, b'}')?;
    let mut controls = Vec::with_capacity(start + raw.len() - end + 1);
    controls.extend_from_slice(&raw[..start]);
    controls.extend_from_slice(&raw[end - 1..]);
    serde_json::from_slice(&controls).ok()
}

fn blank_end(raw: &[u8], mut pos: usize) -> usize {
    while matches!(raw.get(pos), Some(b' ' | b'\n' | b'\r' | b'\t')) {
        pos += 1;
    }
    pos
}

fn punct(raw: &[u8], pos: usize, expected: u8) -> Option<usize> {
    let pos = blank_end(raw, pos);
    (*raw.get(pos)? == expected).then_some(pos + 1)
}

fn field(raw: &[u8], pos: usize) -> Option<(&str, usize)> {
    let mut keys = serde_json::Deserializer::from_slice(&raw[pos..]).into_iter::<&str>();
    let key = keys.next()?.ok()?;
    Some((key, punct(raw, pos + keys.byte_offset(), b':')?))
}

fn skip(raw: &[u8], pos: usize) -> Option<usize> {
    let mut values =
        serde_json::Deserializer::from_slice(&raw[pos..]).into_iter::<serde::de::IgnoredAny>();
    values.next()?.ok()?;
    Some(pos + values.byte_offset())
}

fn input_start(raw: &[u8]) -> Option<usize> {
    let mut pos = punct(raw, 0, b'{')?;
    loop {
        let (name, value) = field(raw, pos)?;
        if name == "input" {
            return punct(raw, value, b'[');
        }
        pos = punct(raw, skip(raw, value)?, b',')?;
    }
}

/// The end of the first words of the user, or `pos` if they do not come early. Agents that work side
/// by side share a session, but each one has a task of its own.
fn opening_end(raw: &[u8], pos: usize) -> usize {
    #[derive(Deserialize)]
    struct Item<'a> {
        #[serde(borrow, default)]
        role: Option<Cow<'a, str>>,
    }
    let mut at = Some(pos);
    for _ in 0..MIN_ITEMS {
        let Some(start) = at else { break };
        let mut items = serde_json::Deserializer::from_slice(&raw[start..]).into_iter::<Item>();
        let Some(Ok(item)) = items.next() else { break };
        let end = start + items.byte_offset();
        if item.role.as_deref() == Some("user") {
            return end;
        }
        at = punct(raw, end, b',');
    }
    pos
}
