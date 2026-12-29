//! The far side of a request: puts the body together again. See [`super::draft`] for its form.

use super::draft::{END, ITEM, KNOWN_ITEMS, KNOWN_TEXT, TEXT};
use super::shelf::{Key, Shelf, Step};
use crate::payload::{self, CHUNK, JsonInput, Payload, ReadError};
use crate::resources::memory::{Charge, Kind};
use serde_json::Value;
use std::sync::Arc;

/// The JSON text of one request in memory. Large strings do not count, because they are in files.
const MAX_JSON: usize = 64 * 1024 * 1024;
/// What a mark costs on top of its bytes, so that a body of nothing but marks stays small.
const MARK: usize = 64;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Refused {
    /// The request refers to something that is not on the shelf.
    #[error("unknown reference")]
    Missed,
    #[error("malformed request: {0}")]
    Malformed(String),
    #[error("the request exceeds {0} bytes")]
    TooLarge(usize),
    #[error("insufficient memory for the request")]
    Busy,
    #[error("payload spool: {0}")]
    Spool(std::io::Error),
}

impl From<ReadError> for Refused {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Spool(error) => Self::Spool(error),
            ReadError::Limit(limit) | ReadError::JsonLimit { limit, .. } => Self::TooLarge(limit),
            error => Self::Malformed(error.to_string()),
        }
    }
}

/// A part of the request that later ones can name.
pub(crate) struct Kept {
    content: Content,
    _charge: Option<Charge>,
}

enum Content {
    Item(Vec<Piece>),
    Text(Text),
}

enum Piece {
    Json(Vec<u8>),
    Text(u32),
    Items { first: u32, count: u32 },
}

/// A JSON string with its quotes. The payload holds its content when it is large.
struct Text {
    json: Vec<u8>,
    size: usize,
    payload: Option<Arc<Payload>>,
}

/// A request that is arriving.
pub(crate) struct Upload {
    body: Vec<Piece>,
    item: Option<Vec<Piece>>,
    text: Option<TextInput>,
    json: Vec<u8>,
    marks: Option<Numbers>,
    next_item: u32,
    next_text: u32,
    steps: Vec<Step<Content>>,
    received: usize,
    /// The part that is in memory.
    resident: usize,
    charge: Charge,
}

impl Upload {
    pub(crate) fn new() -> Self {
        Self {
            body: Vec::new(),
            item: None,
            text: None,
            json: Vec::new(),
            marks: Some(Numbers::new(None, 2)),
            next_item: 0,
            next_text: 0,
            steps: Vec::new(),
            received: 0,
            resident: 0,
            charge: Charge::new(Kind::Work),
        }
    }

    pub(crate) fn push(&mut self, mut data: &[u8]) -> Result<(), Refused> {
        self.received += data.len();
        let limit = payload::http_limit(true);
        if self.received > limit {
            return Err(Refused::TooLarge(limit));
        }
        loop {
            if let Some(numbers) = &mut self.marks {
                let Some((&byte, rest)) = data.split_first() else {
                    return Ok(());
                };
                data = rest;
                if numbers.push(byte)? {
                    self.numbered()?;
                }
                continue;
            }
            let end = data.iter().position(|byte| *byte < b' ');
            let (json, rest) = data.split_at(end.unwrap_or(data.len()));
            self.json(json)?;
            let Some((&mark, rest)) = rest.split_first() else {
                return Ok(());
            };
            data = rest;
            self.mark(mark)?;
        }
    }

    fn json(&mut self, json: &[u8]) -> Result<(), Refused> {
        if let Some(text) = &mut self.text {
            let kept = text.push(json)?;
            return self.grow(kept);
        }
        self.grow(json.len())?;
        self.json.extend_from_slice(json);
        Ok(())
    }

    fn grow(&mut self, bytes: usize) -> Result<(), Refused> {
        self.resident = self.resident.saturating_add(bytes);
        if self.resident > MAX_JSON {
            return Err(Refused::TooLarge(MAX_JSON));
        }
        if !self.charge.try_grow(bytes) {
            return Err(Refused::Busy);
        }
        Ok(())
    }

    fn mark(&mut self, mark: u8) -> Result<(), Refused> {
        self.grow(MARK)?;
        if self.text.is_none() {
            self.end_json()?;
        }
        match (mark, &self.text, &self.item) {
            (ITEM, None, None) => self.item = Some(Vec::new()),
            (TEXT, None, _) => self.text = Some(TextInput::default()),
            (KNOWN_TEXT, None, _) => self.marks = Some(Numbers::new(Some(mark), 1)),
            (KNOWN_ITEMS, None, None) => self.marks = Some(Numbers::new(Some(mark), 2)),
            (END, Some(_), _) => self.end_text()?,
            (END, None, Some(_)) => self.end_item(),
            _ => return Err(Refused::Malformed("unexpected mark".into())),
        }
        Ok(())
    }

    fn numbered(&mut self) -> Result<(), Refused> {
        let Some(Numbers { mark, found, .. }) = self.marks.take() else {
            return Ok(());
        };
        let piece = match (mark, found.as_slice()) {
            (None, &[item, text]) => {
                self.next_item = item;
                self.next_text = text;
                return Ok(());
            }
            (Some(KNOWN_TEXT), &[number]) => Piece::Text(number),
            (_, &[first, count]) => {
                self.grow((count as usize).saturating_mul(MARK))?;
                let items = first..first.checked_add(count).ok_or(Refused::Missed)?;
                self.steps
                    .extend(items.map(|number| Step::Use(Key::Item(number))));
                Piece::Items { first, count }
            }
            _ => return Err(Refused::Malformed("unexpected mark".into())),
        };
        self.add(piece);
        Ok(())
    }

    fn add(&mut self, piece: Piece) {
        self.item.as_mut().unwrap_or(&mut self.body).push(piece);
    }

    fn end_json(&mut self) -> Result<(), Refused> {
        if self.json.is_empty() {
            return Ok(());
        }
        let json = std::mem::take(&mut self.json);
        // It would name a file of this server, which the other one cannot know.
        if holds_marker(&json)? {
            return Err(Refused::Malformed("reference to a file".into()));
        }
        self.add(Piece::Json(json));
        Ok(())
    }

    fn end_text(&mut self) -> Result<(), Refused> {
        let text = self.text.take().unwrap_or_default().finish()?;
        let key = Key::Text(self.next_text);
        self.add(Piece::Text(self.next_text));
        self.next_text = self.next_text.wrapping_add(1);
        self.steps.push(Step::Keep {
            key,
            size: text.size,
            value: Content::Text(text),
            texts: Vec::new(),
        });
        Ok(())
    }

    fn end_item(&mut self) {
        let pieces = self.item.take().unwrap_or_default();
        let (mut size, mut texts) = (0, Vec::new());
        for piece in &pieces {
            match piece {
                Piece::Json(json) => size += json.len(),
                Piece::Text(number) => texts.push(*number),
                Piece::Items { .. } => {}
            }
        }
        let first = self.next_item;
        self.next_item = first.wrapping_add(1);
        self.body.push(Piece::Items { first, count: 1 });
        self.steps.push(Step::Keep {
            key: Key::Item(first),
            value: Content::Item(pieces),
            size,
            texts,
        });
    }

    /// Puts what is new on the shelf and returns the JSON text of the body. `scope` gets the files
    /// of its large strings. The shelf is cleared when the node has no memory for it.
    pub(crate) fn finish(
        mut self,
        shelf: &mut Shelf<Kept>,
        scope: &Payload,
    ) -> Result<Vec<u8>, Refused> {
        self.end_json()?;
        if self.marks.is_some() || self.text.is_some() || self.item.is_some() {
            return Err(Refused::Malformed("the request is cut off".into()));
        }
        let mut has_room = true;
        for step in self.steps {
            shelf.apply(step.map(|content| {
                let charge = Charge::reserve(Kind::Cache, content.bytes());
                has_room &= charge.is_some();
                Kept {
                    content,
                    _charge: charge,
                }
            }));
        }
        let mut join = Join {
            shelf,
            scope,
            json: Vec::with_capacity(self.resident),
            files: 0,
        };
        let joined = join.pieces(&self.body);
        let json = join.json;
        match has_room {
            true => drop(shelf.trim()),
            false => shelf.clear(),
        }
        joined.map(|()| json)
    }
}

impl Content {
    /// What stays in memory.
    fn bytes(&self) -> usize {
        let json = |piece: &Piece| match piece {
            Piece::Json(json) => json.len(),
            Piece::Text(_) | Piece::Items { .. } => 0,
        };
        match self {
            Self::Item(pieces) => MARK + pieces.iter().map(json).sum::<usize>(),
            Self::Text(text) => MARK + text.json.len(),
        }
    }
}

/// Whether a string in this part holds a marker once it is decoded. No string may go on in another
/// part, because the two could spell a marker together.
fn holds_marker(json: &[u8]) -> Result<bool, Refused> {
    let mut quoted = false;
    let mut rest = json;
    while let Some(at) = memchr::memchr2(b'"', b'\\', rest) {
        let escapes = rest[at] == b'\\';
        quoted ^= !escapes;
        rest = rest
            .get(at + 1 + usize::from(escapes)..)
            .unwrap_or_default();
    }
    if quoted {
        return Err(Refused::Malformed("a string is cut off".into()));
    }
    Ok(payload::contains_spool_marker_bytes(
        &payload::plain_markers(json),
    ))
}

struct Join<'a> {
    shelf: &'a Shelf<Kept>,
    scope: &'a Payload,
    json: Vec<u8>,
    files: usize,
}

impl<'a> Join<'a> {
    fn find(&self, key: Key) -> Result<&'a Content, Refused> {
        let kept = self.shelf.get(key).ok_or(Refused::Missed)?;
        Ok(&kept.content)
    }

    fn pieces(&mut self, pieces: &[Piece]) -> Result<(), Refused> {
        for piece in pieces {
            match piece {
                Piece::Json(json) => self.add(json)?,
                Piece::Text(number) => match self.find(Key::Text(*number))? {
                    Content::Text(text) => self.text(text)?,
                    Content::Item(_) => return Err(Refused::Missed),
                },
                Piece::Items { first, count } => self.items(*first, *count)?,
            }
        }
        Ok(())
    }

    fn items(&mut self, first: u32, count: u32) -> Result<(), Refused> {
        for offset in 0..count {
            if offset > 0 {
                self.add(b",")?;
            }
            match self.find(Key::Item(first.wrapping_add(offset)))? {
                Content::Item(pieces) => self.pieces(pieces)?,
                Content::Text(_) => return Err(Refused::Missed),
            }
        }
        Ok(())
    }

    fn text(&mut self, text: &Text) -> Result<(), Refused> {
        self.add(&text.json)?;
        if let Some(payload) = &text.payload {
            self.files += text.size;
            let limit = payload::http_limit(true);
            if self.files > limit {
                return Err(Refused::TooLarge(limit));
            }
            self.scope.inherit(payload);
        }
        Ok(())
    }

    /// A short request can name a large item many times, so the result has a limit of its own.
    fn add(&mut self, json: &[u8]) -> Result<(), Refused> {
        if self.json.len() + json.len() > MAX_JSON {
            return Err(Refused::TooLarge(MAX_JSON));
        }
        self.json.extend_from_slice(json);
        Ok(())
    }
}

#[derive(Default)]
struct TextInput {
    size: usize,
    json: Vec<u8>,
    large: Option<(JsonInput, Arc<Payload>)>,
}

impl TextInput {
    /// Returns how much more is in memory.
    fn push(&mut self, json: &[u8]) -> Result<usize, Refused> {
        self.size += json.len();
        if let Some((input, _)) = &mut self.large {
            input.push(json)?;
            return Ok(0);
        }
        self.json.extend_from_slice(json);
        if self.json.len() <= CHUNK {
            return Ok(json.len());
        }
        self.enlarge()?;
        Ok(0)
    }

    fn enlarge(&mut self) -> Result<(), Refused> {
        let payload = Arc::new(Payload::default());
        let mut input = JsonInput::new(payload.clone());
        input.push(&std::mem::take(&mut self.json))?;
        self.large = Some((input, payload));
        Ok(())
    }

    fn finish(mut self) -> Result<Text, Refused> {
        // What looks like the name of a file is content here, and has to go to a file itself.
        if self.large.is_none() && holds_marker(&self.json)? {
            self.enlarge()?;
        }
        let Some((input, payload)) = self.large else {
            return Ok(Text {
                json: self.json,
                size: self.size,
                payload: None,
            });
        };
        let Value::String(name) = input.finish()? else {
            return Err(Refused::Malformed("a text has to be a string".into()));
        };
        Ok(Text {
            json: serde_json::to_vec(&name).map_err(ReadError::from)?,
            size: self.size,
            payload: Some(payload),
        })
    }
}

/// The numbers behind a mark, which can arrive in two pieces.
struct Numbers {
    /// Absent for the numbers in front of the body.
    mark: Option<u8>,
    wanted: usize,
    found: Vec<u32>,
    bytes: Vec<u8>,
}

impl Numbers {
    fn new(mark: Option<u8>, wanted: usize) -> Self {
        Self {
            mark,
            wanted,
            found: Vec::with_capacity(2),
            bytes: Vec::with_capacity(5),
        }
    }

    /// Returns whether all numbers are there.
    fn push(&mut self, byte: u8) -> Result<bool, Refused> {
        self.bytes.push(byte);
        if byte & 0x80 == 0 {
            let number = super::frame::take_number(&mut self.bytes.as_slice());
            let number = number.ok_or_else(|| Refused::Malformed("invalid number".into()))?;
            self.found.push(number);
            self.bytes.clear();
        } else if self.bytes.len() > 5 {
            return Err(Refused::Malformed("invalid number".into()));
        }
        Ok(self.found.len() == self.wanted)
    }
}
