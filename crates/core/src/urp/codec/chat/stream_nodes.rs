//! The nodes of a stream that is being written, and where their pieces go.

use super::reasoning::format_of;
use super::stream_chunk::{Chunk, Entry, Piece};
use super::write::is_from_subagent;
use super::{Form, ORIGIN, calls, citations, parts, thoughts};
use crate::urp::{
    ApiError, BuiltinTool, Citation, Delta, Generated, Kind, Layout, Media, Medium, Node, Protocol,
    ReasoningSurface, Sealed, Slot, Source, ToolSyntax,
    codec::stream::take_deltas,
    codec::value::{Object, Put},
    codec::{seal, write_opaque},
};
use serde_json::{Map, Value};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Nodes {
    open: HashMap<u32, Open>,
    calls: usize,
    has_function_call: bool,
    /// The number of the next entry of `reasoning_details`.
    entries: u64,
    /// Characters of content so far.
    length: u64,
    /// The events of this batch go back into a frame of this protocol.
    framed: bool,
    /// That frame holds its content as a list.
    listed: bool,
}

/// A node that the client has seen the start of.
struct Open {
    home: Home,
    /// Bytes of its text or arguments that went out.
    sent: usize,
    /// Citations that went out.
    cited: usize,
    /// Where its text starts in the content.
    start: u64,
    /// Whether its state went out.
    sealed: bool,
    /// The fragments of a state that only goes out as a whole.
    fragments: Option<Sealed>,
}

/// Where the pieces of a node go.
enum Home {
    Content,
    /// A thought inside of the content.
    Part,
    Refusal,
    /// The members for the words and the state of a thought.
    Words,
    /// An entry that this protocol wrote.
    Entry(Named),
    Thought(Thought),
    Audio,
    Call(usize, ToolSyntax),
    FunctionCall,
    /// Written at its end.
    Whole,
    /// The client has no place for it.
    Nowhere,
}

/// What every piece of an entry repeats.
struct Named {
    id: Option<String>,
    index: Option<u64>,
    encrypted: bool,
}

/// A thought of another protocol.
#[derive(Default)]
struct Thought {
    id: Option<String>,
    origin: Option<Protocol>,
    /// The number of the entry with its words, once it has one.
    index: Option<u64>,
    part: u32,
    redacted: bool,
}

impl Nodes {
    /// Starts a batch, with the frame that its events came in.
    pub fn enter(&mut self, frame: Option<&Layout>) {
        let content = frame
            .and_then(super::response::choice_layout)
            .and_then(|choice| choice.nested("delta"))
            .and_then(|delta| delta.get("content"));
        self.framed = frame.is_some();
        self.listed = matches!(content, Some(Slot::List(_)));
    }

    pub fn has_calls(&self) -> bool {
        self.calls > 0
    }

    pub fn has_function_call(&self) -> bool {
        self.has_function_call
    }

    /// Writes a node that the stream did not announce.
    pub fn whole(&mut self, node: Node, form: &Form<'_>, chunk: &mut Chunk) {
        let index = self.open.keys().max().map_or(0, |last| last + 1);
        self.start(index, node.clone(), form, chunk);
        self.done(index, node, form, chunk);
    }

    pub fn start(&mut self, index: u32, mut node: Node, form: &Form<'_>, chunk: &mut Chunk) {
        // A stream has no place for it but a thought, which would come after the answer.
        let is_lone_state = node.is_lone_state() && node.layout(ORIGIN).is_none();
        let mut deltas = take_deltas(&mut node);
        if let Kind::Reasoning(thought) = &mut node.kind
            && let Some(sealed) = thought.sealed.take()
        {
            deltas.push(Delta::Sealed {
                sealed,
                complete: true,
            });
        }
        let home = match is_lone_state {
            true => Home::Nowhere,
            false => self.find_home(index, node, form, chunk),
        };
        let open = Open {
            home,
            sent: 0,
            cited: 0,
            start: self.length,
            sealed: false,
            fragments: None,
        };
        self.open.insert(index, open);
        for delta in deltas {
            self.delta(index, delta, form, chunk);
        }
    }

    fn find_home(
        &mut self,
        index: u32,
        mut node: Node,
        form: &Form<'_>,
        chunk: &mut Chunk,
    ) -> Home {
        if is_from_subagent(&node) {
            return Home::Nowhere;
        }
        let origin = node.native.as_ref().map(|native| native.origin());
        let layout = node.take_layout(ORIGIN);
        match node.kind {
            Kind::Text(_) => Home::Content,
            Kind::Refusal(_) => Home::Refusal,
            Kind::Reasoning(thought) => {
                if layout.is_typed("thinking") {
                    return Home::Part;
                }
                if !layout.is_empty() {
                    let is_encrypted = |kind: &str| kind == thoughts::ENCRYPTED;
                    let named = Named {
                        id: node.id,
                        index: match layout.get("index") {
                            Some(Slot::Raw(index)) => index.as_u64(),
                            _ => None,
                        },
                        encrypted: layout.token("type", is_encrypted).is_some(),
                    };
                    named.name(chunk.entry(index));
                    return Home::Entry(named);
                }
                if form.hides && !self.framed {
                    return Home::Nowhere;
                }
                chunk.words.get_or_insert_default();
                if origin.is_none_or(|origin| origin == ORIGIN) {
                    return Home::Words;
                }
                Home::Thought(Thought {
                    id: node.id,
                    origin,
                    redacted: thought.redacted,
                    ..Thought::default()
                })
            }
            Kind::ToolCall(call) if layout.is_typed("name") => {
                self.has_function_call = true;
                chunk.function_call.put("name", call.name);
                Home::FunctionCall
            }
            Kind::ToolCall(call) => {
                let at = self.calls;
                self.calls += 1;
                let piece = chunk.call(at, call.syntax);
                piece.start = Some((call.call_id, call.name));
                piece.signature = node
                    .signature
                    .and_then(|state| seal::close(state, Protocol::Gemini, form.issuer));
                Home::Call(at, call.syntax)
            }
            Kind::Media(media) if media.medium == Medium::Audio => {
                start_audio(*media, node.id, &mut chunk.audio);
                Home::Audio
            }
            // An image generation call ends as an image.
            Kind::BuiltinCall(call)
                if layout.is_empty() && call.tool != BuiltinTool::ImageGeneration =>
            {
                Home::Nowhere
            }
            Kind::Opaque(opaque) if opaque.origin != ORIGIN => Home::Nowhere,
            Kind::Media(_) | Kind::BuiltinCall(_) | Kind::Opaque(_) => Home::Whole,
            Kind::ToolResult(_)
            | Kind::BuiltinResult(_)
            | Kind::ConfigUpdate(_)
            | Kind::Compaction(_)
            | Kind::Empty => Home::Nowhere,
        }
    }

    pub fn delta(&mut self, index: u32, delta: Delta, form: &Form<'_>, chunk: &mut Chunk) {
        let Some(open) = self.open.get_mut(&index) else {
            return;
        };
        match (delta, &open.home) {
            (
                Delta::Text {
                    text,
                    logprobs,
                    citations,
                },
                Home::Content,
            ) => {
                open.sent += text.len();
                self.length += text.chars().count() as u64;
                chunk.scores.content.extend(logprobs);
                if !text.is_empty() {
                    chunk.content(index, false).text.push_str(&text);
                }
                self.cite(index, citations, chunk);
            }
            (Delta::Text { text, logprobs, .. }, Home::Refusal) => {
                open.sent += text.len();
                chunk.scores.refusal.extend(logprobs);
                if !text.is_empty() {
                    chunk.refusal.get_or_insert_default().push_str(&text);
                }
            }
            (
                Delta::Reasoning {
                    surface,
                    part,
                    text,
                    logprobs,
                },
                _,
            ) => {
                chunk.scores.reasoning.extend(logprobs);
                self.think(index, surface, part, text, form, chunk);
            }
            (Delta::Sealed { sealed, complete }, _) => {
                self.seal(index, sealed, complete, form, chunk);
            }
            (Delta::Signature { signature }, Home::Call(at, syntax)) => {
                chunk.call(*at, *syntax).signature =
                    seal::close(signature, Protocol::Gemini, form.issuer);
            }
            (Delta::Arguments { mut text }, Home::Call(at, syntax)) => {
                // Only the first piece can hold all of the arguments.
                let whole = open.sent == 0 && !self.framed && !text.trim_ascii().is_empty();
                open.sent += text.len();
                if whole {
                    text = calls::portable(text, *syntax);
                }
                let piece = chunk.call(*at, *syntax);
                piece.arguments.get_or_insert_default().push_str(&text);
            }
            (Delta::Arguments { text }, Home::FunctionCall) => {
                open.sent += text.len();
                append(&mut chunk.function_call, "arguments", text);
            }
            (Delta::Recording { data }, Home::Audio) => {
                open.sent += data.len();
                chunk.audio.put("data", data);
            }
            (Delta::Transcript { text }, Home::Audio) => {
                append(&mut chunk.audio, "transcript", text);
            }
            (Delta::Generated { id, generated }, Home::Audio) => {
                chunk.audio.put_some("id", id);
                chunk.audio.put_some("expires_at", generated.expires_at);
            }
            // The protocol shows no progress of anything else.
            _ => {}
        }
    }

    fn think(
        &mut self,
        index: u32,
        surface: ReasoningSurface,
        part: u32,
        mut text: String,
        form: &Form<'_>,
        chunk: &mut Chunk,
    ) {
        let Some(open) = self.open.get_mut(&index) else {
            return;
        };
        let mut summary = surface == ReasoningSurface::Summary;
        match &mut open.home {
            Home::Part => {
                open.sent += text.len();
                chunk.content(index, true).text.push_str(&text);
                return;
            }
            Home::Words => {}
            Home::Entry(named) => {
                let entry = chunk.entry(index);
                named.name(entry);
                entry.summary = summary;
                entry.words.get_or_insert_default().push_str(&text);
            }
            Home::Thought(thought) => {
                if std::mem::replace(&mut thought.part, part) != part && open.sent > 0 {
                    text.insert_str(0, "\n\n");
                }
                // The provider only shows a summary, but calls it its thinking.
                summary &= thought.origin != Some(Protocol::Messages);
                let told = match thought.origin {
                    Some(Protocol::Messages) => true,
                    Some(Protocol::Responses) => summary,
                    _ => false,
                };
                if told && form.details && !text.is_empty() {
                    let number = *thought.index.get_or_insert_with(|| next(&mut self.entries));
                    let entry = chunk.entry(index);
                    entry.index = Some(number);
                    entry.summary = summary;
                    entry.format = thought.origin.and_then(format_of);
                    entry.words.get_or_insert_default().push_str(&text);
                }
            }
            _ => return,
        }
        open.sent += text.len();
        if form.copies(surface == ReasoningSurface::Summary) {
            chunk.copy.get_or_insert_default().push_str(&text);
        }
        // A frame of this protocol repeats the words of its entries by itself.
        if !(self.framed && matches!(open.home, Home::Entry(_))) {
            chunk.words.get_or_insert_default().push_str(&text);
        }
    }

    fn seal(
        &mut self,
        index: u32,
        sealed: Sealed,
        complete: bool,
        form: &Form<'_>,
        chunk: &mut Chunk,
    ) {
        let Some(open) = self.open.get_mut(&index) else {
            return;
        };
        // Only unwrapped native fragments may pass straight through: clients can replace rather
        // than append a delta.
        if !complete && (sealed.model.is_some() || matches!(open.home, Home::Thought(_))) {
            if let Home::Entry(named) = &open.home {
                let entry = chunk.entry(index);
                named.name(entry);
                entry.waits = true;
            }
            match &mut open.fragments {
                Some(held) => held.value.push_str(&sealed.value),
                held => *held = Some(sealed),
            }
            return;
        }
        match &mut open.home {
            Home::Part => {
                chunk.content(index, true).signature = seal::close(sealed, ORIGIN, form.issuer);
            }
            Home::Words => {
                if let Some(state) = seal::close(sealed, ORIGIN, form.issuer) {
                    chunk.state.get_or_insert_default().push_str(&state);
                }
            }
            Home::Entry(named) => {
                let entry = chunk.entry(index);
                named.name(entry);
                entry.sealed = Some(sealed);
            }
            Home::Thought(thought) => thought.write_state(sealed, &mut self.entries, chunk),
            _ => return,
        }
        open.sealed = true;
        open.fragments = None;
    }

    /// Writes the states whose nodes are still open, in front of the finish reason. Clients do not
    /// look for one behind it.
    pub fn seal_all(&mut self, form: &Form<'_>, chunk: &mut Chunk) {
        let waiting = self.open.iter_mut();
        let waiting = waiting.filter_map(|(index, open)| Some((*index, open.fragments.take()?)));
        let mut waiting: Vec<_> = waiting.collect();
        waiting.sort_unstable_by_key(|(index, _)| *index);
        for (index, state) in waiting {
            self.seal(index, state, true, form, chunk);
        }
    }

    /// Writes citations of a text, also after its end.
    pub fn cite(&mut self, index: u32, citations: Vec<Citation>, chunk: &mut Chunk) {
        let Some(open) = self.open.get_mut(&index) else {
            return;
        };
        open.cited += citations.len();
        let length = self.length - open.start;
        let citations = citations
            .into_iter()
            .filter_map(|citation| citations::write(citation, open.start, length));
        chunk.annotations.extend(citations);
    }

    /// Writes what the pieces of a node left out.
    pub fn done(&mut self, index: u32, node: Node, form: &Form<'_>, chunk: &mut Chunk) {
        let Some(open) = self.open.get_mut(&index) else {
            return;
        };
        let (sent, cited, sealed) = (open.sent, open.cited, open.sealed);
        let rest = |text: String| match text.get(sent..) {
            Some(rest) if sent > 0 => rest.to_owned(),
            Some(_) => text,
            None => String::new(),
        };
        match (&open.home, node.kind) {
            (Home::Content, Kind::Text(mut text)) => {
                let delta = Delta::Text {
                    text: rest(text.text),
                    logprobs: Vec::new(),
                    citations: text.citations.split_off(cited.min(text.citations.len())),
                };
                self.delta(index, delta, form, chunk);
            }
            (Home::Refusal, Kind::Refusal(refusal)) if refusal.text.len() > sent => {
                let delta = Delta::Text {
                    text: rest(refusal.text),
                    logprobs: Vec::new(),
                    citations: Vec::new(),
                };
                self.delta(index, delta, form, chunk);
            }
            (Home::Call(_, syntax), Kind::ToolCall(call)) => {
                let mut text = rest(call.arguments.unwrap_or_default());
                if sent == 0 && !self.framed && text.trim_ascii().is_empty() {
                    text = calls::portable(text, *syntax);
                }
                if !text.is_empty() {
                    self.delta(index, Delta::Arguments { text }, form, chunk);
                }
            }
            (
                Home::Words | Home::Entry(_) | Home::Thought(_) | Home::Part,
                Kind::Reasoning(mut thought),
            ) => {
                let state = thought.sealed.take().filter(|_| !sealed);
                if self.framed {
                    if let Some(state) = state {
                        self.seal(index, state, true, form, chunk);
                    }
                    return;
                }
                let mut node = Node::new(node.role, Kind::Reasoning(thought));
                for delta in take_deltas(&mut node).into_iter().filter(|_| sent == 0) {
                    self.delta(index, delta, form, chunk);
                }
                if let Some(state) = state {
                    self.seal(index, state, true, form, chunk);
                }
            }
            (Home::Whole, kind) => {
                let node = Node { kind, ..node };
                self.write_whole(index, node, form, chunk);
            }
            _ => {}
        }
    }

    fn write_whole(&mut self, index: u32, mut node: Node, form: &Form<'_>, chunk: &mut Chunk) {
        let layout = node.take_layout(ORIGIN);
        let whole = |part| Piece {
            node: index,
            whole: Some(part),
            ..Piece::default()
        };
        match node.kind {
            Kind::Media(media) => {
                let mut signed = Map::new();
                let signature = node
                    .signature
                    .and_then(|state| seal::close(state, Protocol::Gemini, form.issuer));
                if let Some(signature) = signature {
                    super::put_signature(&signature, &mut signed);
                }
                let position = parts::Position::answer(&media, !layout.is_empty());
                match parts::media(*media, layout, signed, position, form) {
                    Ok(images) if self.listed => {
                        chunk.content.extend(images.into_iter().map(whole));
                    }
                    Ok(images) => chunk.images.extend(images),
                    Err(error) => {
                        chunk.error = Some(ApiError {
                            code: Some("unsupported_content".to_owned()),
                            message: Some(error.to_string()),
                            ..ApiError::default()
                        });
                    }
                }
            }
            Kind::BuiltinCall(call) if !layout.is_empty() => {
                chunk.entry(index).whole = Some(thoughts::server_call(call, node.id, layout));
            }
            Kind::Opaque(opaque) => {
                let part = write_opaque(opaque, node.cache.as_ref());
                chunk.content.push(whole(part));
            }
            _ => {}
        }
    }
}

fn next(entries: &mut u64) -> u64 {
    *entries += 1;
    *entries - 1
}

impl Named {
    fn name(&self, entry: &mut Entry) {
        entry.id.clone_from(&self.id);
        entry.index = self.index;
        entry.encrypted = self.encrypted;
    }
}

impl Thought {
    /// A signature joins the entry of the words that it proves. Any other state is an entry of its
    /// own.
    fn write_state(&mut self, sealed: Sealed, entries: &mut u64, chunk: &mut Chunk) {
        let signs = sealed.signs_text || (sealed.origin == Protocol::Messages && !self.redacted);
        let known = self.index.filter(|_| signs);
        let entry = Entry {
            id: self.id.take(),
            index: Some(known.unwrap_or_else(|| next(entries))),
            encrypted: !signs,
            sealed: Some(sealed),
            ..Entry::default()
        };
        // Not the index of a node, so that this entry stays apart from the words.
        chunk.entries.push((u32::MAX, entry));
    }
}

fn append(object: &mut Object, key: &str, text: String) {
    match object.get_mut(key) {
        Some(Value::String(held)) => held.push_str(&text),
        _ => object.put(key, text),
    }
}

fn start_audio(media: Media, id: Option<String>, audio: &mut Object) {
    let Generated {
        transcript,
        expires_at,
        ..
    } = media.generated.unwrap_or_default();
    audio.put_some("id", id);
    if let Source::Inline { data } = media.source
        && !data.is_empty()
    {
        audio.put("data", data);
    }
    audio.put_some("transcript", transcript);
    audio.put_some("expires_at", expires_at);
}
