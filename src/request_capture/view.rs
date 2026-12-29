//! Reads a capture back. The stored bytes go through the codecs of the gateway once more, so that
//! nothing derived is ever stored and an old capture profits from a repaired codec.

use super::{CaptureRecord, Opening, RequestCaptureStore, shared};
use bytes::Bytes;
use futures_util::Stream;
use monoize_core::config::ProviderType;
use monoize_core::urp::codec::images::{Operation, openai};
use monoize_core::urp::codec::{chat, gemini, messages, responses};
use monoize_core::urp::{Protocol, remote};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;
use tokio::sync::{Semaphore, mpsc};

mod answer;
mod clip;

use answer::answer;
use clip::{Blob, Clipper, markers};

const MAX_FRAMES: usize = 20_000;
/// An open capture takes several times its size in memory.
static OPENED: Semaphore = Semaphore::const_new(1);

#[derive(Debug)]
pub enum ReadError {
    /// The file is gone.
    Missing,
    Damaged(String),
}

impl From<io::Error> for ReadError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Self::Missing,
            _ => Self::Damaged(error.to_string()),
        }
    }
}

impl RequestCaptureStore {
    /// The capture for the dashboard. Without `has_upstream` it only has what the client sent and
    /// got.
    pub async fn view(
        &self,
        record: &CaptureRecord,
        has_upstream: bool,
    ) -> Result<Map<String, Value>, ReadError> {
        let path = self.dump_dir().join(&record.file_name);
        opened(move || {
            let mut capture = Capture::read(&path, has_upstream)?;
            let blobs = std::mem::take(&mut capture.blobs);
            let mut clipper = Clipper::new(&blobs, None);
            let mut shown = capture.show(&mut clipper);
            shown.insert("size_bytes".into(), shared::size_with_texts(&path)?.into());
            Ok(shown)
        })
        .await
    }

    /// The whole text behind a reference in the view of the same caller.
    pub async fn text(
        &self,
        record: &CaptureRecord,
        has_upstream: bool,
        reference: String,
    ) -> Result<Option<String>, ReadError> {
        let path = self.dump_dir().join(&record.file_name);
        opened(move || {
            let mut capture = Capture::read(&path, has_upstream)?;
            let blobs = std::mem::take(&mut capture.blobs);
            let mut clipper = Clipper::new(&blobs, Some(&reference));
            capture.show(&mut clipper);
            Ok(clipper.found)
        })
        .await
    }

    /// The lines of the file, as far as the caller may see them.
    pub fn export(
        &self,
        record: &CaptureRecord,
        has_upstream: bool,
    ) -> impl Stream<Item = io::Result<Bytes>> + Send + use<> {
        let path = self.dump_dir().join(&record.file_name);
        let (lines, received) = mpsc::channel(64);
        tokio::task::spawn_blocking(move || {
            if let Err(error) = export(&path, has_upstream, &lines) {
                let _ = lines.blocking_send(Err(error));
            }
        });
        tokio_stream::wrappers::ReceiverStream::new(received)
    }
}

async fn opened<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ReadError> + Send + 'static,
) -> Result<T, ReadError> {
    let _turn = OPENED.acquire().await.expect("never closed");
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|error| ReadError::Damaged(error.to_string()))?
}

fn lines(path: &Path) -> io::Result<impl Iterator<Item = io::Result<Vec<u8>>>> {
    let file = File::open(path)?;
    let is_packed = path.extension().is_some_and(|kind| kind == "zst");
    let reader: Box<dyn BufRead> = match is_packed {
        true => Box::new(BufReader::new(zstd::Decoder::new(file)?)),
        false => Box::new(BufReader::new(file)),
    };
    let texts = shared::texts_dir(path);
    let restored = move |line: io::Result<_>| Ok(shared::restore(line?, &texts));
    Ok(reader.split(b'\n').map(restored))
}

fn export(
    path: &Path,
    has_upstream: bool,
    out: &mpsc::Sender<io::Result<Bytes>>,
) -> io::Result<()> {
    #[derive(Deserialize)]
    struct Line {
        k: String,
        id: Option<String>,
        lane: Option<String>,
    }
    let read = |line: &[u8]| serde_json::from_slice::<Line>(line).ok();
    let is_shown = |line: &Line| has_upstream || is_client_line(&line.k, line.lane.as_deref());
    let mut wanted = HashSet::new();
    if !has_upstream {
        for line in lines(path)? {
            let line = line?;
            if read(&line).is_some_and(|it| it.k != "blob" && is_shown(&it)) {
                let text = String::from_utf8_lossy(&line);
                wanted.extend(markers(&text).map(|(_, id)| id.to_owned()));
            }
        }
    }
    for line in lines(path)? {
        let mut line = line?;
        let Some(known) = read(&line) else {
            break;
        };
        let is_wanted = known.id.is_some_and(|id| wanted.contains(&id));
        let is_shown = match known.k.as_str() {
            "blob" => has_upstream || is_wanted,
            kind => has_upstream || is_client_line(kind, known.lane.as_deref()),
        };
        if is_shown {
            if known.k == "end" && !has_upstream {
                let mut end = serde_json::from_slice(&line)?;
                drop_upstream_reasons(&mut end);
                line = serde_json::to_vec(&end)?;
            }
            line.push(b'\n');
            if out.blocking_send(Ok(line.into())).is_err() {
                break;
            }
        }
    }
    Ok(())
}

fn is_client_line(kind: &str, lane: Option<&str>) -> bool {
    match kind {
        "gap" => lane.is_some_and(|lane| lane.starts_with("client_")),
        kind => matches!(kind, "start" | "end") || kind.starts_with("client_"),
    }
}

/// Leaves out the reasons that tell what happened between the gateway and its upstreams.
fn drop_upstream_reasons(end: &mut Value) {
    let Some(Value::Array(reasons)) = end.get_mut("reasons") else {
        return;
    };
    reasons.retain(|reason| reason == "error" || reason == "client_left");
    let is_abnormal = !reasons.is_empty();
    end["abnormal"] = is_abnormal.into();
}

/// `None` in it stands for URP, as everywhere in the codecs.
#[derive(Clone, Copy, PartialEq)]
struct Codec(Option<Protocol>);

impl Codec {
    fn of_client(protocol: &str) -> Option<Self> {
        Some(Self(Some(match protocol {
            "urp" => return Some(Self(None)),
            "responses" => Protocol::Responses,
            "chat_completions" => Protocol::ChatCompletion,
            "anthropic_messages" => Protocol::Messages,
            "gemini" => Protocol::Gemini,
            "image_generations" | "image_edits" => Protocol::OpenaiImage,
            _ => return None,
        })))
    }

    fn of_upstream(provider_type: ProviderType) -> Option<Self> {
        match provider_type {
            ProviderType::Urp => Some(Self(None)),
            provider_type => provider_type.wire().map(|wire| Self(Some(wire))),
        }
    }

    /// The request as URP, without what only its own protocol can read.
    fn request(self, body: Value) -> Option<Value> {
        let request = match self.0 {
            None => remote::decode_request(body),
            Some(Protocol::Responses) => responses::decode_request(body),
            Some(Protocol::ChatCompletion) => chat::decode_request(body),
            Some(Protocol::Messages) => messages::decode_request(body),
            Some(Protocol::Gemini) => gemini::decode_request(body),
            Some(Protocol::OpenaiImage) => openai::decode_request(body, Operation::Generation),
            Some(Protocol::OpenrouterImage | Protocol::Replicate) => return None,
        };
        let mut request = serde_json::to_value(request.ok()?).ok()?;
        drop_native(&mut request);
        Some(request)
    }
}

fn drop_native(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(drop_native),
        Value::Object(fields) => {
            fields.remove("native");
            for (name, field) in fields {
                // The client chose the names in a schema.
                if !matches!(name.as_str(), "parameters" | "schema" | "arguments") {
                    drop_native(field);
                }
            }
        }
        _ => {}
    }
}

enum Piece {
    Bytes(String),
    Message(Value),
}

#[derive(Default)]
struct Flow {
    status: Value,
    headers: Value,
    pieces: Vec<(u64, Piece)>,
}

struct Call {
    number: Value,
    attempt: Value,
    via: Value,
    path: Value,
    headers: Value,
    body: Value,
    response: Flow,
}

struct Capture {
    opening: Opening,
    has_upstream: bool,
    blobs: HashMap<String, Blob>,
    client_request: Option<(Value, Value)>,
    client: Flow,
    attempts: Vec<Value>,
    calls: Vec<Call>,
    gaps: Vec<Value>,
    end: Option<Value>,
    last_ms: u64,
}

impl Capture {
    fn read(path: &Path, has_upstream: bool) -> Result<Self, ReadError> {
        let mut lines = lines(path)?;
        let first = lines
            .next()
            .ok_or_else(|| ReadError::Damaged("the file is empty".into()))??;
        let opening = serde_json::from_slice(&first)
            .map_err(|error| ReadError::Damaged(error.to_string()))?;
        let mut capture = Self {
            opening,
            has_upstream,
            blobs: HashMap::new(),
            client_request: None,
            client: Flow::default(),
            attempts: Vec::new(),
            calls: Vec::new(),
            gaps: Vec::new(),
            end: None,
            last_ms: 0,
        };
        for line in lines {
            // A crash can cut the last line.
            let Ok(line) = serde_json::from_slice(&line?) else {
                break;
            };
            capture.take(line);
        }
        Ok(capture)
    }

    fn call(&mut self, number: &Value) -> Option<&mut Call> {
        self.calls.iter_mut().rev().find(|it| it.number == *number)
    }

    fn take(&mut self, mut line: Value) {
        let kind = line["k"].take();
        let kind = kind.as_str().unwrap_or_default();
        if !self.has_upstream && kind != "blob" && !is_client_line(kind, line["lane"].as_str()) {
            return;
        }
        let at_ms = line["t"].as_u64().unwrap_or(self.last_ms);
        self.last_ms = self.last_ms.max(at_ms);
        let mut field = |name: &str| line[name].take();
        match kind {
            "blob" => {
                let Value::String(id) = field("id") else {
                    return;
                };
                let text = match (field("text"), field("json")) {
                    (Value::String(text), _) => Some(text),
                    (_, Value::Null) => None,
                    (_, list) => Some(list.to_string()),
                };
                let bytes = field("bytes").as_u64().unwrap_or(0);
                self.blobs.insert(id, Blob { text, bytes });
            }
            "client_request" => self.client_request = Some((field("headers"), field("body"))),
            "client_status" => {
                self.client.status = field("status");
                self.client.headers = field("headers");
            }
            "client_data" => {
                if let Value::String(text) = field("text") {
                    self.client.pieces.push((at_ms, Piece::Bytes(text)));
                }
            }
            "attempt" | "attempt_end" => self.take_attempt(kind, at_ms, line),
            "call" => self.calls.push(Call {
                number: field("c"),
                attempt: field("n"),
                via: field("via"),
                path: Value::Null,
                headers: json!([]),
                body: field("body"),
                response: Flow::default(),
            }),
            "call_head" | "status" | "data" | "message" => self.take_call(kind, at_ms, line),
            "gap" => self.gaps.push(json!({
                "t": at_ms,
                "lane": field("lane"),
                "call": field("c"),
                "segments": field("segments"),
                "bytes": field("bytes"),
                "reason": field("reason"),
            })),
            "end" => {
                if !self.has_upstream {
                    drop_upstream_reasons(&mut line);
                }
                self.end = Some(line);
            }
            _ => {}
        }
    }

    fn take_attempt(&mut self, kind: &str, at_ms: u64, mut line: Value) {
        if kind == "attempt" {
            self.attempts.push(json!({
                "number": line["n"].take(),
                "provider_id": line["provider_id"].take(),
                "channel_id": line["channel_id"].take(),
                "provider_type": line["provider_type"].take(),
                "upstream_model": line["upstream_model"].take(),
                "transforms": line["transforms"].take(),
                "error": null,
                "started_ms": at_ms,
            }));
        } else if let Some(attempt) = self
            .attempts
            .iter_mut()
            .find(|attempt| attempt["number"] == line["n"])
        {
            attempt["error"] = line["error"].take();
        }
    }

    fn take_call(&mut self, kind: &str, at_ms: u64, mut line: Value) {
        let number = line["c"].take();
        let Some(call) = self.call(&number) else {
            return;
        };
        match kind {
            "call_head" => {
                call.path = line["path"].take();
                call.headers = line["headers"].take();
            }
            "status" => {
                call.response.status = line["status"].take();
                call.response.headers = line["headers"].take();
            }
            _ => {
                let piece = match (kind, line["text"].take()) {
                    ("data", Value::String(text)) => Piece::Bytes(text),
                    (_, Value::String(text)) => Piece::Message(parsed(text)),
                    _ => Piece::Message(line["body"].take()),
                };
                call.response.pieces.push((at_ms, piece));
            }
        }
    }

    fn show(self, clipper: &mut Clipper<'_>) -> Map<String, Value> {
        let client = Codec::of_client(&self.opening.protocol);
        let end = self.end.unwrap_or_default();
        let is_complete = end["t"].is_u64();
        let reasons = end["reasons"].as_array().cloned().unwrap_or_default();
        let mut attempts = self.attempts;
        for attempt in &mut attempts {
            attempt["calls"] = json!([]);
        }
        for call in self.calls {
            let Some(attempt) = attempts.iter_mut().find(|it| it["number"] == call.attempt) else {
                continue;
            };
            let provider_type = attempt["provider_type"].as_str();
            let provider_type = provider_type.and_then(ProviderType::from_str);
            let upstream = provider_type.and_then(Codec::of_upstream);
            let compare =
                self.client_request.as_ref().and_then(|(_, sent)| {
                    match has_same_format(&self.opening.protocol, sent, provider_type?, &call.body)
                    {
                        true => {
                            Some(json!({"form": "native", "client": sent, "upstream": call.body}))
                        }
                        false => Some(json!({
                            "form": "urp",
                            "client": client?.request(clipper.unclipped(sent.clone()))?,
                            "upstream": upstream?.request(clipper.unclipped(call.body.clone()))?,
                        })),
                    }
                });
            let shown = json!({
                "number": call.number,
                "via": call.via,
                "path": call.path,
                "headers": call.headers,
                "body": clipper.clip(call.body),
                "response": call.response.show(upstream, clipper),
                "compare": clipper.clip(compare.unwrap_or_default()),
            });
            if let Value::Array(calls) = &mut attempt["calls"] {
                calls.push(shown);
            }
        }
        let request = self
            .client_request
            .map(|(headers, body)| json!({"headers": headers, "body": clipper.clip(body)}));
        let shown = json!({
            "is_complete": is_complete,
            "protocol": self.opening.protocol,
            "stream": self.opening.stream,
            "duration_ms": self.last_ms,
            "abnormal": !is_complete || !reasons.is_empty(),
            "reasons": reasons,
            "has_upstream": self.has_upstream,
            "client_request": request,
            "client_response": self.client.show(client, clipper),
            "attempts": clipper.clip(Value::Array(attempts)),
            "gaps": self.gaps,
        });
        match shown {
            Value::Object(fields) => fields,
            _ => unreachable!("written as an object above"),
        }
    }
}

/// Whether two bodies can be compared as they are. URP has no codec for embeddings and decisions.
fn has_same_format(
    protocol: &str,
    sent: &Value,
    provider_type: ProviderType,
    forwarded: &Value,
) -> bool {
    if protocol == "embeddings" {
        // The name covers the formats of OpenAI and of Gemini. Only the former has an `input`.
        return sent.get("input").is_some() == forwarded.get("input").is_some();
    }
    let decisions = provider_type.decision_format();
    decisions.is_some_and(|format| format.as_str() == protocol)
        || Codec::of_client(protocol)
            .is_some_and(|client| Codec::of_upstream(provider_type) == Some(client))
}

struct Frame {
    at_ms: u64,
    event: Option<String>,
    data: Value,
}

impl Flow {
    fn show(self, codec: Option<Codec>, clipper: &mut Clipper<'_>) -> Value {
        let (mut frames, is_body) = split(self.pieces);
        let answer = codec.and_then(|codec| answer(codec, &frames, is_body));
        let omitted = frames.len().saturating_sub(MAX_FRAMES);
        frames.truncate(MAX_FRAMES);
        let frames: Vec<Value> = frames
            .into_iter()
            .map(|frame| {
                let data = clipper.clip(frame.data);
                json!({"t": frame.at_ms, "event": frame.event, "data": data})
            })
            .collect();
        let headers = match self.headers {
            Value::Null => json!([]),
            headers => headers,
        };
        json!({
            "status": self.status,
            "headers": headers,
            "frames": frames,
            "omitted_frames": omitted,
            "answer": clipper.clip(answer.unwrap_or_default()),
        })
    }
}

fn parsed(text: String) -> Value {
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

/// The SSE frames and messages behind the chunks. `true` when the chunks are one JSON body.
fn split(pieces: Vec<(u64, Piece)>) -> (Vec<Frame>, bool) {
    let mut frames = Vec::new();
    let mut open = String::new();
    // Where the search for the end of a frame goes on. A frame with an image has many chunks.
    let mut searched = 0;
    let mut is_body = None;
    let mut at_ms = 0;
    for (arrived_ms, piece) in pieces {
        at_ms = arrived_ms;
        let text = match piece {
            Piece::Bytes(text) => text,
            Piece::Message(data) => {
                frames.push(Frame {
                    at_ms,
                    event: None,
                    data,
                });
                continue;
            }
        };
        open.push_str(&text);
        if is_body.is_none() {
            let start = open.trim_start().chars().next();
            is_body = start.map(|start| matches!(start, '{' | '['));
        }
        while is_body == Some(false)
            && let Some(end) = frame_end(&open, searched)
        {
            let rest = open.split_off(end);
            let frame = std::mem::replace(&mut open, rest);
            frames.extend(sse_frame(&frame, at_ms));
            searched = 0;
        }
        searched = open.floor_char_boundary(open.len().saturating_sub(2));
    }
    if is_body == Some(true) {
        frames.push(Frame {
            at_ms,
            event: None,
            data: parsed(open),
        });
    } else {
        frames.extend(sse_frame(&open, at_ms));
    }
    (frames, is_body == Some(true))
}

fn frame_end(text: &str, from: usize) -> Option<usize> {
    let rest = &text[from..];
    let ends = ["\n\n", "\n\r\n"].map(|mark| rest.find(mark).map(|at| from + at + mark.len()));
    ends.into_iter().flatten().min()
}

fn sse_frame(text: &str, at_ms: u64) -> Option<Frame> {
    let mut event = None;
    let mut data: Option<String> = None;
    for line in text.lines() {
        let value = |rest: &str| rest.strip_prefix(' ').unwrap_or(rest).to_owned();
        if let Some(rest) = line.strip_prefix("event:") {
            event = Some(value(rest));
        } else if let Some(rest) = line.strip_prefix("data:") {
            match &mut data {
                Some(data) => {
                    data.push('\n');
                    data.push_str(&value(rest));
                }
                None => data = Some(value(rest)),
            }
        }
    }
    let data = match data {
        Some(data) => parsed(data),
        // A comment, which keeps the connection alive.
        None if !text.trim().is_empty() => Value::String(text.trim().to_owned()),
        None => return None,
    };
    Some(Frame { at_ms, event, data })
}
