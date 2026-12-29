//! Reads a stream of OpenAI or OpenRouter.
//!
//! The stream has no frame that ends it. It is complete when the provider closes it behind a
//! finished image.

use super::answer::{TIMES, read_error, untouched};
use super::{picture, usage};
use crate::urp::{
    BuiltinCall, BuiltinTool, Delta, End, EventKind, Executor, FinishReason, Generated, Head, Kind,
    Node, Protocol, Reader, Role, Status, StreamEvent, Usage,
    codec::DecodeStream,
    codec::openai,
    codec::stream::Assembly,
    codec::value::{filled, signed, small, string},
};
use serde_json::Value;

#[derive(Debug, Default)]
pub struct StreamDecoder<const ROUTER: bool> {
    assembly: Assembly,
    head: Head,
    /// The image that so far only has previews.
    pending: Option<Pending>,
    images: Vec<u32>,
    usage: Option<Usage>,
}

#[derive(Debug, Clone, Copy)]
struct Pending {
    node: u32,
    previews: u32,
}

impl<const ROUTER: bool> StreamDecoder<ROUTER> {
    const ORIGIN: Protocol = match ROUTER {
        true => Protocol::OpenrouterImage,
        false => Protocol::OpenaiImage,
    };

    pub fn new() -> Self {
        Self::default()
    }
}

impl<const ROUTER: bool> DecodeStream for StreamDecoder<ROUTER> {
    fn push(&mut self, name: Option<&str>, data: Value) -> Vec<StreamEvent> {
        if self.assembly.has_ended() {
            return Vec::new();
        }
        let failed = data.get("error").is_some_and(Value::is_object);
        // An error frame can hold the type of the error, so the name of the event comes first.
        let named = name.filter(|name| !matches!(*name, "" | "message"));
        let kind = named.or_else(|| data.get("type")?.as_str());
        let kind = kind.unwrap_or_default().to_owned();
        let object = match data {
            Value::Object(object) => object,
            other => return self.opaque(kind, other),
        };
        let mut reader = Reader::new(object);
        let read = match kind.rsplit('.').next() {
            Some("error") => return self.error(reader),
            _ if failed => return self.error(reader),
            Some("partial_image") => self.preview(&mut reader),
            Some("completed") => self.image(&mut reader),
            _ => None,
        };
        if read.is_none() {
            return self.opaque(kind, untouched(reader));
        }
        let _ = reader.take("type", string);
        self.assembly
            .take(Self::ORIGIN, Some(&kind), Some(reader.finish()))
    }

    fn finish(&mut self) -> Vec<StreamEvent> {
        if !self.assembly.has_ended() && self.pending.is_none() && !self.images.is_empty() {
            let mut end = End::new(Status::Completed);
            end.finish = Some(FinishReason::Stop);
            end.usage = self.usage.take();
            let output = self.assembly.streamed(self.images.iter().copied());
            self.assembly.done(output, end);
        }
        self.assembly.disconnected()
    }
}

impl<const ROUTER: bool> StreamDecoder<ROUTER> {
    fn opaque(&mut self, name: String, data: Value) -> Vec<StreamEvent> {
        self.assembly.push(EventKind::Opaque {
            origin: Self::ORIGIN,
            name: name.clone(),
            data,
        });
        self.assembly.take(Self::ORIGIN, Some(&name), None)
    }

    /// OpenAI puts the members of the error into the frame, others into an object.
    fn error(&mut self, mut reader: Reader) -> Vec<StreamEvent> {
        let _ = reader.take("type", |value| {
            (value == "error").then_some(()).ok_or(value)
        });
        let nested = reader.take("error", |value| read_error(Self::ORIGIN, value));
        let (error, layout) = match nested {
            Some(error) => (error, Some(reader.finish())),
            None => (openai::error(Self::ORIGIN, reader), None),
        };
        self.assembly.error(error);
        self.assembly.take(Self::ORIGIN, Some("error"), layout)
    }

    /// Every frame can tell the time, and OpenRouter only does so with the image.
    fn head(&mut self, reader: &mut Reader) {
        let mut head = self.head.clone();
        if let Some(model) = reader.take("model", filled) {
            head.model = model;
        }
        let time = TIMES.into_iter().find_map(|key| reader.take(key, signed));
        head.created_at = time.or(head.created_at);
        if head != self.head || !self.assembly.has_started() {
            self.head = head;
            self.assembly.head(self.head.clone());
        }
    }

    /// `None` leaves the reader untouched.
    fn preview(&mut self, reader: &mut Reader) -> Option<()> {
        let format = reader.peek("output_format").and_then(Value::as_str);
        let format = format.map(str::to_owned);
        let Kind::Media(media) = picture::read_image(reader, format.as_deref())?.kind else {
            return None;
        };
        self.head(reader);
        let pending = self.pending.get_or_insert_with(|| Pending {
            node: self.assembly.open(call()),
            previews: 0,
        });
        let index = reader.take("partial_image_index", small);
        let index = index.unwrap_or(pending.previews);
        pending.previews += 1;
        let delta = Delta::Preview {
            index,
            source: media.source,
            media_type: media.media_type,
        };
        self.assembly.delta(pending.node, delta);
        Some(())
    }

    /// `None` leaves the reader untouched.
    fn image(&mut self, reader: &mut Reader) -> Option<()> {
        let format = reader.peek("output_format").and_then(Value::as_str);
        let format = format.map(str::to_owned);
        let mut node = picture::read_image(reader, format.as_deref())?;
        if let Kind::Media(media) = &mut node.kind {
            let own = media.generated.take().unwrap_or_default();
            media.generated = Some(Generated {
                revised_prompt: own.revised_prompt,
                ..picture::read_facts(reader)
            });
        }
        self.head(reader);
        // A stream with several images repeats the totals of the whole request with each of them.
        if let Some(usage) = reader.take("usage", |value| usage::read(Self::ORIGIN, value)) {
            self.usage = Some(usage.clone());
            self.assembly.push(EventKind::Usage {
                usage: Box::new(usage),
            });
        }
        let index = match self.pending.take() {
            Some(pending) => {
                self.assembly.close(pending.node, Some(node));
                pending.node
            }
            None => {
                let index = self.assembly.open(node);
                self.assembly.close(index, None);
                index
            }
        };
        self.images.push(index);
        Some(())
    }
}

/// An image that is still in the making.
fn call() -> Node {
    Node::new(
        Role::Assistant,
        Kind::BuiltinCall(BuiltinCall {
            tool: BuiltinTool::ImageGeneration,
            search: None,
            executor: Executor::Provider,
            call_id: None,
            name: None,
            server: None,
            arguments: None,
            is_error: false,
            caller: None,
        }),
    )
}
