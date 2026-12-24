//! Reads a prediction and its stream.

use super::ORIGIN;
use crate::urp::{
    ApiError, Delta, End, EventKind, FinishReason, Generated, Head, Kind, Media, Medium, Native,
    Node, Reader, Response, Role, Source, Status, StreamEvent, TokenCounts, Transcript, Usage,
    codec::images::picture,
    codec::media::{medium_of, split_data_url},
    codec::stream::Assembly,
    codec::usage::{self, Group},
    codec::value::filled,
    codec::{DecodeStream, Malformed},
};
use serde_json::Value;

const COUNTS: &[Group] = &[(
    "",
    &[
        ("input_token_count", |counts: &mut TokenCounts| {
            &mut counts.input
        }),
        ("output_token_count", |counts| &mut counts.output),
    ],
)];

/// The files that models make, by the end of their address.
const FILES: [(&str, Medium, &str); 11] = [
    ("png", Medium::Image, "image/png"),
    ("jpg", Medium::Image, "image/jpeg"),
    ("jpeg", Medium::Image, "image/jpeg"),
    ("webp", Medium::Image, "image/webp"),
    ("gif", Medium::Image, "image/gif"),
    ("svg", Medium::Image, "image/svg+xml"),
    ("mp4", Medium::Video, "video/mp4"),
    ("webm", Medium::Video, "video/webm"),
    ("mp3", Medium::Audio, "audio/mpeg"),
    ("wav", Medium::Audio, "audio/wav"),
    ("ogg", Medium::Audio, "audio/ogg"),
];

/// The host of files that Replicate stores itself.
const STORAGE: &str = "replicate.delivery";

pub fn decode_response(body: Value) -> Result<Response, Malformed> {
    let Value::Object(body) = body else {
        return Err(Malformed::new("replicate response must be object"));
    };
    let mut reader = Reader::new(body);
    let nodes = reader.take("output", |output| Ok(read_output(output)));
    let nodes = nodes.unwrap_or_default();
    let error = reader.take("error", filled).map(failure);
    let status = reader.take("status", filled);
    let mut end = End::new(match status.as_deref() {
        Some("failed") => Status::Failed,
        Some("canceled" | "aborted") => Status::Cancelled,
        Some("starting") => Status::Queued,
        Some("processing") => Status::InProgress,
        _ if error.is_some() => Status::Failed,
        _ => Status::Completed,
    });
    end.finish = (end.status == Status::Completed).then_some(FinishReason::Stop);
    end.error = error;
    let counts = reader.group("metrics", |metrics| usage::read(COUNTS, metrics));
    // A model that does not count tokens can report zeros.
    let counts = counts.filter(|counts| counts.input.max(counts.output) > Some(0));
    end.usage = counts.map(|counts| Usage {
        counts,
        ..Usage::default()
    });
    Ok(Response {
        head: Head {
            id: reader.take("id", filled).unwrap_or_default(),
            model: reader.take("model", filled).unwrap_or_default(),
            created_at: reader.take("created_at", seconds),
            native: Some(Native::new(ORIGIN, reader.finish())),
            ..Head::default()
        },
        output: Transcript {
            messages: Vec::new(),
            nodes,
        },
        end,
    })
}

fn seconds(value: Value) -> Result<i64, Value> {
    let time = value.as_str().and_then(|text| text.parse().ok());
    let seconds = time.map(|time: jiff::Timestamp| time.as_second());
    seconds.ok_or(value)
}

/// A text model streams a list of fragments, and an image model returns the addresses of its files.
fn read_output(output: Value) -> Vec<Node> {
    let text = match output {
        Value::Null => return Vec::new(),
        Value::String(text) => text,
        Value::Array(items) if items.iter().all(Value::is_string) => {
            let texts = items.into_iter().filter_map(|item| filled(item).ok());
            let texts: Vec<String> = texts.collect();
            if texts.iter().all(|text| is_file(text)) {
                return texts.into_iter().map(read_text).collect();
            }
            texts.concat()
        }
        other => other.to_string(),
    };
    match text.is_empty() {
        true => Vec::new(),
        false => vec![read_text(text)],
    }
}

/// The medium and the type of the file behind an address, when it is one of a file.
fn file_of(url: &str) -> Option<(Medium, Option<&'static str>)> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return None;
    }
    let path = url.split(['?', '#']).next()?;
    let (_, end) = path.rsplit_once('.')?;
    let known = FILES
        .iter()
        .find(|(name, ..)| end.eq_ignore_ascii_case(name));
    match known {
        Some((_, medium, media_type)) => Some((*medium, Some(*media_type))),
        None => path.contains(STORAGE).then_some((Medium::Image, None)),
    }
}

fn is_file(text: &str) -> bool {
    file_of(text).is_some() || text.starts_with("data:")
}

fn read_text(text: String) -> Node {
    let (source, medium, media_type) = match split_data_url(text) {
        Ok((media_type, data)) => {
            let medium = media_type.as_deref().map_or(Medium::Image, medium_of);
            (Source::Inline { data }, medium, media_type)
        }
        Err(text) => match file_of(&text) {
            Some((medium, media_type)) => {
                let media_type = media_type.map(str::to_owned);
                (Source::Url { url: text }, medium, media_type)
            }
            None => return Node::text(Role::Assistant, text),
        },
    };
    let media = Media {
        medium,
        media_type,
        generated: Some(Generated::default()),
        ..picture::media(source)
    };
    Node::new(Role::Assistant, Kind::Media(Box::new(media)))
}

/// A failed request has a body in the form of RFC 9457.
pub fn decode_error(body: Value) -> ApiError {
    let text = |key: &str| body[key].as_str().filter(|text| !text.is_empty());
    match text("detail").or_else(|| text("title")) {
        Some(message) => failure(message.to_owned()),
        None => ApiError::default(),
    }
}

fn failure(message: String) -> ApiError {
    ApiError {
        code: Some("replicate_error".to_owned()),
        message: Some(message),
        ..ApiError::default()
    }
}

/// The frames hold plain text, apart from the last ones, which hold a small object.
#[derive(Debug, Default)]
pub struct StreamDecoder {
    assembly: Assembly,
    text: Option<u32>,
    nodes: u32,
}

impl StreamDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    fn output(&mut self, text: String) {
        if self.text.is_none() && is_file(&text) {
            let file = self.assembly.open(read_text(text));
            self.assembly.close(file, None);
            self.nodes += 1;
            return;
        }
        let index = *self.text.get_or_insert_with(|| {
            self.nodes += 1;
            self.assembly.open(Node::text(Role::Assistant, ""))
        });
        let delta = Delta::Text {
            text,
            logprobs: Vec::new(),
            citations: Vec::new(),
        };
        self.assembly.delta(index, delta);
    }

    fn done(&mut self, status: Status, error: Option<ApiError>) {
        let mut end = End::new(status);
        end.finish = (end.status == Status::Completed).then_some(FinishReason::Stop);
        end.error = error;
        let output = self.assembly.streamed(0..self.nodes);
        self.assembly.done(output, end);
    }
}

impl DecodeStream for StreamDecoder {
    fn push(&mut self, name: Option<&str>, data: Value) -> Vec<StreamEvent> {
        if self.assembly.has_ended() {
            return Vec::new();
        }
        let name = name.unwrap_or_default();
        if matches!(name, "output" | "error" | "done") && !self.assembly.has_started() {
            self.assembly.head(Head::default());
        }
        match name {
            "output" => self.output(plain(data)),
            "error" => self.done(Status::Failed, Some(failure(message(data)))),
            "done" => match member(&data, "reason").as_deref() {
                Some("canceled") => self.done(Status::Cancelled, None),
                Some("error") => self.done(Status::Failed, None),
                _ => self.done(Status::Completed, None),
            },
            _ => self.assembly.push(EventKind::Opaque {
                origin: ORIGIN,
                name: name.to_owned(),
                data,
            }),
        }
        self.assembly.take(ORIGIN, Some(name), None)
    }

    fn finish(&mut self) -> Vec<StreamEvent> {
        self.assembly.disconnected()
    }
}

fn plain(data: Value) -> String {
    match data {
        Value::String(text) => text,
        other => other.to_string(),
    }
}

/// A member of the object in a frame, which can arrive as text.
fn member(data: &Value, name: &str) -> Option<String> {
    let parsed = data
        .as_str()
        .and_then(|text| serde_json::from_str::<Value>(text).ok());
    let value = parsed.as_ref().unwrap_or(data).get(name)?;
    value.as_str().map(str::to_owned)
}

fn message(data: Value) -> String {
    member(&data, "detail").unwrap_or_else(|| plain(data))
}
