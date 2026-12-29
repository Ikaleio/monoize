//! Writes a stream.
//!
//! The frame of a finished image also reports the usage, which another protocol only knows at the
//! end. The last image therefore waits for it, and any earlier one goes out when the next arrives.

use super::ORIGIN;
use super::reply::{Asked, Words, failure, write_error};
use crate::urp::{
    ApiError, Delta, End, EventKind, Head, Kind, Layout, Media, Node, Source, StreamEvent, Usage,
    codec::images::Operation,
    codec::images::picture::{Shown, media, show},
    codec::value::{Object, Put},
    codec::{Client, EncodeStream, WireFrame},
};
use serde_json::{Map, Value};

#[derive(Debug)]
pub struct StreamEncoder {
    asked: Asked,
    head: Head,
    words: Words,
    /// An image that is finished but not reported.
    waiting: Option<Object>,
    delivered: bool,
    frames: Vec<WireFrame>,
}

impl StreamEncoder {
    pub fn new(client: &Client<'_>) -> Self {
        Self {
            asked: Asked::of(client),
            head: Head::default(),
            words: Words::default(),
            waiting: None,
            delivered: false,
            frames: Vec::new(),
        }
    }
}

impl EncodeStream for StreamEncoder {
    fn push(&mut self, events: Vec<StreamEvent>) -> Vec<WireFrame> {
        let mut layout = None;
        let mut usage = None;
        for StreamEvent { frame, kind } in events {
            let native = frame.and_then(|frame| frame.native);
            layout = layout.or(native.and_then(|native| native.into_layout(ORIGIN)));
            match kind {
                EventKind::Start { head } | EventKind::Progress { head } => self.head = *head,
                EventKind::Usage { usage: total } => usage = Some(*total),
                EventKind::NodeDelta {
                    delta:
                        Delta::Preview {
                            index,
                            source: source @ Source::Inline { .. },
                            media_type,
                        },
                    ..
                } => {
                    let preview = Media {
                        media_type,
                        ..media(source)
                    };
                    self.preview(index, preview, layout.take());
                }
                EventKind::NodeDone { node, .. } => {
                    self.finish(*node, layout.take(), usage.take());
                }
                EventKind::Done { output, end, .. } => {
                    for entry in output.into_iter().filter(|entry| entry.index.is_none()) {
                        self.finish(entry.node, None, None);
                    }
                    self.done(*end);
                }
                EventKind::Error { error } => {
                    self.release(None);
                    self.error(*error, layout.take());
                }
                EventKind::Opaque { origin, name, data } if origin == ORIGIN => {
                    self.send(name, data);
                }
                // The protocol has frames for images only.
                EventKind::MessageStart { .. }
                | EventKind::MessageDone { .. }
                | EventKind::NodeStart { .. }
                | EventKind::NodeDelta { .. }
                | EventKind::NodeAmend { .. }
                | EventKind::Echo { .. }
                | EventKind::Opaque { .. } => {}
            }
        }
        std::mem::take(&mut self.frames)
    }
}

impl StreamEncoder {
    fn send(&mut self, name: String, data: Value) {
        self.frames.push(WireFrame {
            name: Some(name.into()),
            data,
        });
    }

    fn send_image(&mut self, step: &str, mut object: Object, layout: Option<Layout>) {
        let family = match self.asked.operation {
            Operation::Generation => "image_generation",
            Operation::Edit => "image_edit",
        };
        let name = format!("{family}.{step}");
        object.put("type", name.as_str());
        let data = layout.unwrap_or_default().fill(object);
        self.send(name, Value::Object(data));
    }

    /// Writes the members that every frame of an image has. `own` is the layout of the image in a
    /// response that did not come as a stream.
    fn image(
        &self,
        media: Media,
        layout: Option<&Layout>,
        own: &Layout,
    ) -> Option<(Object, Option<Value>)> {
        let Shown {
            item: mut object,
            mut facts,
            svg_usage,
        } = show(media, layout.unwrap_or(own))?;
        if layout.is_none() {
            self.asked.complete(&mut facts);
        }
        object.extend(facts);
        self.asked
            .write_time(&self.head, "created_at", layout, &mut object);
        Some((object, svg_usage))
    }

    fn preview(&mut self, index: u32, media: Media, layout: Option<Layout>) {
        let Some((mut object, _)) = self.image(media, layout.as_ref(), &Layout::default()) else {
            return;
        };
        let layout_of = layout.as_ref();
        if layout_of.is_none_or(|layout| layout.is_typed("partial_image_index")) {
            object.put("partial_image_index", index);
        }
        self.send_image("partial_image", object, layout);
    }

    fn finish(&mut self, mut node: Node, layout: Option<Layout>, usage: Option<Usage>) {
        self.words.add(&node.kind);
        self.asked.observe(&node);
        let own = node.take_layout(ORIGIN);
        let Kind::Media(media) = node.kind else {
            return;
        };
        let Some((mut object, svg_usage)) = self.image(*media, layout.as_ref(), &own) else {
            return;
        };
        let whole = self.head.native.as_ref();
        let native = layout.is_some() || whole.is_some_and(|native| native.origin() == ORIGIN);
        self.asked.write_model(&self.head, native, &mut object);
        object.put_some("svg_usage", svg_usage);
        self.release(None);
        self.delivered = true;
        if layout.is_some() || usage.is_some() {
            object.put_some(
                "usage",
                usage.and_then(|usage| self.asked.write_usage(usage)),
            );
            self.send_image("completed", object, layout);
        } else {
            self.waiting = Some(own.fill(object));
        }
    }

    /// Reports the image that waits.
    fn release(&mut self, usage: Option<Usage>) {
        let Some(mut object) = self.waiting.take() else {
            return;
        };
        object.put_some(
            "usage",
            usage.and_then(|usage| self.asked.write_usage(usage)),
        );
        let mut image = Value::Object(object);
        self.words.explain(&mut image);
        if let Value::Object(object) = image {
            self.send_image("completed", object, None);
        }
    }

    fn done(&mut self, end: End) {
        let error = failure(&end);
        self.release(end.usage);
        if let Some(error) = error {
            self.error(error, None);
        } else if !self.delivered {
            self.error(self.words.instead_of_image(), None);
        }
    }

    /// Writes the error into the frame itself where the provider had it there.
    fn error(&mut self, error: ApiError, layout: Option<Layout>) {
        let flat = layout.is_none()
            && error
                .native
                .as_ref()
                .is_some_and(|native| native.origin() == ORIGIN);
        let mut error = write_error(error);
        let data = if flat {
            error.put("type", "error");
            Value::Object(error)
        } else {
            let mut object = Map::new();
            object.put("type", "error");
            object.put("error", error);
            Value::Object(layout.unwrap_or_default().fill(object))
        };
        self.send("error".to_owned(), data);
    }
}
