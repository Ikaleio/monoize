//! The client side of a request: the body cut into parts that the far server may still know.
//!
//! On the wire a request is the JSON text of its body with marks in it. JSON text holds no control
//! characters, so each mark is one of them:
//!
//! - [`ITEM`] … [`END`] around a part that gets the next item number.
//! - [`TEXT`] … [`END`] around a JSON string, with its quotes, that gets the next text number.
//! - [`KNOWN_ITEMS`] with a first number and a count: that many items, with commas between them.
//! - [`KNOWN_TEXT`] with a number.
//!
//! In front of the text stand the first item number and the first text number of this request.
//! Whoever writes a request picks the numbers, so no request waits for an answer to another one.

use super::frame::put_number;
use super::shelf::{Key, Shelf, Step};
use crate::keyed_hash::{Digest, digest, digest_bytes, hasher};
use crate::payload;
use serde_json::Value;
use std::collections::HashMap;

pub(super) const ITEM: u8 = 1;
pub(super) const TEXT: u8 = 2;
pub(super) const END: u8 = 3;
pub(super) const KNOWN_ITEMS: u8 = 4;
pub(super) const KNOWN_TEXT: u8 = 5;

/// A string of this size gets a number of its own. It then survives a change around it, such as a
/// cache marker that moves on to the next message.
const MIN_TEXT: usize = 1024;
/// JSON text between two entries that is shorter than this is not worth a number.
const MIN_ITEM: usize = 64;

#[derive(Debug)]
pub(crate) struct Draft {
    parts: Vec<Part>,
}

#[derive(Debug)]
enum Part {
    Loose(Vec<u8>),
    Item { pieces: Vec<Piece>, digest: Digest },
}

#[derive(Debug)]
enum Piece {
    Json(Vec<u8>),
    /// The string as the payload holds it, so a large one is only the name of its file.
    Text {
        text: String,
        digest: Digest,
    },
}

impl Draft {
    /// Takes the body of [`super::encode_request`] apart.
    pub(crate) fn new(body: &Value) -> Self {
        let mut cutter = Cutter::default();
        cutter.members(body, &mut |cutter, key, value| match (key, value) {
            ("input", Value::Array(units)) => cutter.items(units),
            ("request", Value::Object(_)) => {
                cutter.members(value, &mut |cutter, key, value| match (key, value) {
                    ("tools", Value::Array(tools)) => cutter.items(tools),
                    _ => cutter.value(value),
                });
            }
            _ => cutter.value(value),
        });
        cutter.cut();
        Self {
            parts: cutter.parts,
        }
    }

    /// What it takes in memory.
    pub(crate) fn bytes(&self) -> usize {
        let piece = |piece: &Piece| match piece {
            Piece::Json(json) => json.len(),
            Piece::Text { text, .. } => text.len(),
        };
        let part = |part: &Part| match part {
            Part::Loose(json) => json.len(),
            Part::Item { pieces, .. } => pieces.iter().map(piece).sum(),
        };
        self.parts.iter().map(part).sum()
    }
}

#[derive(Default)]
struct Cutter {
    parts: Vec<Part>,
    pieces: Vec<Piece>,
    json: Vec<u8>,
}

impl Cutter {
    fn members(&mut self, object: &Value, write: &mut dyn FnMut(&mut Self, &str, &Value)) {
        let members = object.as_object().into_iter().flatten();
        self.list(b"{}", members, |cutter, (key, value)| {
            cutter.plain(key);
            cutter.json.push(b':');
            write(cutter, key, value);
        });
    }

    fn items(&mut self, values: &[Value]) {
        self.list(b"[]", values, |cutter, value| {
            cutter.cut();
            cutter.value(value);
            cutter.cut();
        });
    }

    fn value(&mut self, value: &Value) {
        match value {
            Value::String(text) if is_large(text) => {
                self.end_json();
                self.pieces.push(Piece::Text {
                    text: text.clone(),
                    digest: digest_bytes(text.as_bytes()),
                });
            }
            Value::Array(values) => self.list(b"[]", values, Self::value),
            Value::Object(_) => self.members(value, &mut |cutter, _, value| cutter.value(value)),
            _ => self.plain(value),
        }
    }

    fn list<T>(
        &mut self,
        brackets: &[u8; 2],
        entries: impl IntoIterator<Item = T>,
        mut write: impl FnMut(&mut Self, T),
    ) {
        self.json.push(brackets[0]);
        for (at, entry) in entries.into_iter().enumerate() {
            if at > 0 {
                self.json.push(b',');
            }
            write(self, entry);
        }
        self.json.push(brackets[1]);
    }

    fn plain(&mut self, value: &(impl serde::Serialize + ?Sized)) {
        serde_json::to_writer(&mut self.json, value).expect("JSON goes into memory");
    }

    fn end_json(&mut self) {
        if !self.json.is_empty() {
            self.pieces
                .push(Piece::Json(std::mem::take(&mut self.json)));
        }
    }

    /// Ends the current part.
    fn cut(&mut self) {
        self.end_json();
        let mut pieces = std::mem::take(&mut self.pieces);
        match pieces.as_mut_slice() {
            [] => {}
            [Piece::Json(json)] if json.len() < MIN_ITEM => {
                self.parts.push(Part::Loose(std::mem::take(json)));
            }
            _ => {
                let mut hasher = hasher();
                for piece in &pieces {
                    match piece {
                        Piece::Json(json) => hasher.update(json),
                        Piece::Text { digest, .. } => {
                            hasher.update(&[TEXT]);
                            hasher.update(digest);
                        }
                    }
                }
                let digest = digest(&hasher);
                self.parts.push(Part::Item { pieces, digest });
            }
        }
    }
}

/// Also a short string that looks like the name of a payload file. Such a name means nothing at the
/// other end, which refuses it anywhere but in a text.
fn is_large(text: &str) -> bool {
    text.len() >= MIN_TEXT || payload::is_spool_marker_str(text)
}

/// What the far server knows.
#[derive(Debug)]
pub(crate) struct Known {
    shelf: Shelf<Digest>,
    items: Numbers,
    texts: Numbers,
}

#[derive(Debug, Default)]
struct Numbers {
    next: u32,
    of: HashMap<Digest, u32>,
}

/// A draft as it goes over the wire.
#[derive(Debug, Default)]
pub(crate) struct Letter {
    pub(crate) chunks: Vec<Chunk>,
    steps: Vec<Step<Digest>>,
}

#[derive(Debug)]
pub(crate) enum Chunk {
    Bytes(Vec<u8>),
    /// A string in payload files. Its length comes out as it is written, and belongs in the step.
    File {
        text: String,
        step: usize,
    },
}

impl Letter {
    pub(crate) fn set_size(&mut self, step: usize, bytes: usize) {
        if let Some(Step::Keep { size, .. }) = self.steps.get_mut(step) {
            *size = bytes;
        }
    }
}

impl Known {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            shelf: Shelf::new(limit),
            items: Numbers::default(),
            texts: Numbers::default(),
        }
    }

    /// `in_full` refers to nothing that an earlier request sent.
    pub(crate) fn write(&mut self, draft: &Draft, in_full: bool) -> Letter {
        let mut writer = Writer {
            known: self,
            in_full,
            new_items: HashMap::new(),
            new_texts: HashMap::new(),
            letter: Letter::default(),
            out: Vec::new(),
            run: None,
            comma: false,
        };
        put_number(&mut writer.out, writer.known.items.next);
        put_number(&mut writer.out, writer.known.texts.next);
        for part in &draft.parts {
            writer.part(part);
        }
        writer.end_run();
        writer.end_bytes();
        writer.letter
    }

    /// Call this in the moment in which the last byte of the letter is sent.
    pub(crate) fn sent(&mut self, letter: Letter) {
        for step in letter.steps {
            if let Step::Keep { key, value, .. } = &step {
                match key {
                    Key::Item(number) => self.items.of.insert(*value, *number),
                    Key::Text(number) => self.texts.of.insert(*value, *number),
                };
            }
            self.shelf.apply(step);
        }
        for (key, digest) in self.shelf.trim() {
            match key {
                Key::Item(number) => self.items.forget(&digest, number),
                Key::Text(number) => self.texts.forget(&digest, number),
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.shelf.clear();
        self.items.of.clear();
        self.texts.of.clear();
    }
}

impl Numbers {
    /// The same content can have got another number since.
    fn forget(&mut self, digest: &Digest, number: u32) {
        if self.of.get(digest) == Some(&number) {
            self.of.remove(digest);
        }
    }

    fn take(&mut self) -> u32 {
        self.next += 1;
        self.next - 1
    }
}

struct Writer<'a> {
    known: &'a mut Known,
    in_full: bool,
    /// What this letter itself brings, for content that it holds twice.
    new_items: HashMap<Digest, u32>,
    new_texts: HashMap<Digest, u32>,
    letter: Letter,
    out: Vec<u8>,
    /// Known items next to each other, as the first number and the count.
    run: Option<(u32, u32)>,
    /// A comma that belongs to the run if it goes on.
    comma: bool,
}

impl Writer<'_> {
    fn part(&mut self, part: &Part) {
        let (pieces, digest) = match part {
            Part::Loose(json) if json == b"," && self.run.is_some() && !self.comma => {
                self.comma = true;
                return;
            }
            Part::Loose(json) => {
                self.end_run();
                self.out.extend_from_slice(json);
                return;
            }
            Part::Item { pieces, digest } => (pieces, digest),
        };
        let earlier = self.known.items.of.get(digest).filter(|_| !self.in_full);
        match self.new_items.get(digest).or(earlier) {
            Some(number) => self.known_item(*number),
            None => self.new_item(pieces, *digest),
        }
    }

    fn known_item(&mut self, number: u32) {
        self.letter.steps.push(Step::Use(Key::Item(number)));
        match &mut self.run {
            Some((first, count)) if self.comma && *first + *count == number => {
                *count += 1;
                self.comma = false;
            }
            _ => {
                self.end_run();
                self.run = Some((number, 1));
            }
        }
    }

    fn end_run(&mut self) {
        if let Some((first, count)) = self.run.take() {
            self.out.push(KNOWN_ITEMS);
            put_number(&mut self.out, first);
            put_number(&mut self.out, count);
        }
        if std::mem::take(&mut self.comma) {
            self.out.push(b',');
        }
    }

    fn new_item(&mut self, pieces: &[Piece], digest: Digest) {
        self.end_run();
        self.out.push(ITEM);
        let mut texts = Vec::new();
        let mut size = 0;
        for piece in pieces {
            match piece {
                Piece::Json(json) => {
                    size += json.len();
                    self.out.extend_from_slice(json);
                }
                Piece::Text { text, digest } => texts.push(self.text(text, *digest)),
            }
        }
        self.out.push(END);
        let number = self.known.items.take();
        self.new_items.insert(digest, number);
        self.letter.steps.push(Step::Keep {
            key: Key::Item(number),
            value: digest,
            size,
            texts,
        });
    }

    fn text(&mut self, text: &str, digest: Digest) -> u32 {
        let earlier = self.known.texts.of.get(&digest).filter(|_| !self.in_full);
        if let Some(number) = self.new_texts.get(&digest).or(earlier) {
            self.out.push(KNOWN_TEXT);
            put_number(&mut self.out, *number);
            return *number;
        }
        self.out.push(TEXT);
        let start = self.out.len();
        if payload::has_large_text(text) {
            self.end_bytes();
            self.letter.chunks.push(Chunk::File {
                text: text.to_owned(),
                step: self.letter.steps.len(),
            });
        } else {
            serde_json::to_writer(&mut self.out, text).expect("JSON goes into memory");
        }
        let size = self.out.len().saturating_sub(start);
        self.out.push(END);
        let number = self.known.texts.take();
        self.new_texts.insert(digest, number);
        self.letter.steps.push(Step::Keep {
            key: Key::Text(number),
            value: digest,
            size,
            texts: Vec::new(),
        });
        number
    }

    fn end_bytes(&mut self) {
        if !self.out.is_empty() {
            let bytes = std::mem::take(&mut self.out);
            self.letter.chunks.push(Chunk::Bytes(bytes));
        }
    }
}
