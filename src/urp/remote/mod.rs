//! URP on the wire between two Monoize servers.
//!
//! Every layout goes along, so the server next to the client can write what the provider sent. The
//! conversation is a list of [`units`], which lets a connection keep the part that both servers
//! know. A stream does not repeat itself: its end refers to the nodes that the deltas built, and a
//! frame refers to the layout of the frame before when they are equal, as in most Chat streams.
//!
//! These bodies are the same over HTTP and over a socket. The other modules only serve the socket:
//! [`frame`] cuts and compresses what goes over it, [`draft`], [`upload`] and [`shelf`] leave out
//! what the other end still knows, and [`reply`] stands for the status line and the headers.

pub(crate) mod draft;
pub(crate) mod frame;
pub(crate) mod reply;
pub(crate) mod shelf;
pub(crate) mod upload;

use super::codec::stream::{apply_delta, take_deltas};
use super::codec::{DecodeStream, EncodeStream, Malformed, WireFrame};
use super::units::{self, Unit};
use super::{
    ApiError, Delta, End, EventKind, Frame, Head, Message, Native, Node, Request, Response,
    StreamEvent, StreamedNode,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// Names the last frame of a stream.
pub const END: &str = "end";

/// `origin` describes the client to the far server, which reads it before the request.
pub fn encode_request(mut request: Request, origin: Option<Value>) -> Value {
    let input = std::mem::take(&mut request.input);
    let nodes: Vec<_> = input.nodes.iter().collect();
    let units: Vec<_> = units::split(&input.messages, &nodes).collect();
    let mut body = json!({"request": request, "input": units});
    if let Some(origin) = origin {
        body["origin"] = origin;
    }
    body
}

pub fn decode_request(body: Value) -> Result<Request, Malformed> {
    #[derive(Deserialize)]
    struct Body {
        request: Request,
        input: Vec<Unit>,
    }
    let Body { mut request, input } = parse(body)?;
    if request.model.trim().is_empty() {
        return Err(Malformed("missing model".into()));
    }
    request.input = units::join(input);
    Ok(request)
}

pub fn encode_response(response: &Response) -> Value {
    let nodes: Vec<_> = response.output.nodes.iter().collect();
    let units: Vec<_> = units::split(&response.output.messages, &nodes).collect();
    json!({"head": response.head, "output": units, "end": response.end})
}

pub fn decode_response(body: Value) -> Result<Response, Malformed> {
    parse::<Whole>(body).map(Whole::join)
}

/// The answer to a request that failed. Nothing is lost on the way to the client.
pub fn encode_error(error: &ApiError) -> Value {
    json!({"error": error})
}

pub fn decode_error(mut body: Value) -> ApiError {
    let error = body.get_mut("error").map(Value::take);
    let error = error.and_then(|error| serde_json::from_value(error).ok());
    error.unwrap_or_default()
}

/// A complete response in the place of a stream. It is the only batch of its stream.
pub fn as_batch(response: Value) -> Value {
    json!({"response": response})
}

#[derive(Deserialize)]
struct Whole {
    head: Head,
    output: Vec<Unit>,
    end: End,
}

impl Whole {
    fn join(self) -> Response {
        let Self { head, output, end } = self;
        Response {
            head,
            output: units::join(output),
            end,
        }
    }
}

fn parse<T: serde::de::DeserializeOwned>(body: Value) -> Result<T, Malformed> {
    serde_json::from_value(body).map_err(|error| Malformed(error.to_string()))
}

#[derive(Serialize)]
struct Batch {
    events: Vec<Wire>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Pushed {
    Events(Vec<Wire>),
    Response(Box<Whole>),
}

#[derive(Serialize, Deserialize)]
struct Wire {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    frame: Option<ShortFrame>,
    kind: WireKind,
}

/// A [`Frame`] without what the frame before it tells. Most tokens then differ in their text alone,
/// which is all that a compressor has to send.
#[derive(Serialize, Deserialize)]
struct ShortFrame {
    /// Absent for the next number in the first event of a batch, and for the same one after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native: Option<Native>,
    /// The layout is that of the last frame that had one.
    #[serde(default, skip_serializing_if = "super::is_false")]
    same_layout: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WireKind {
    Event(EventKind),
    NodeDone {
        index: u32,
        node: Complete,
    },
    Done {
        /// Absent when every message is as its last event left it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        messages: Option<Vec<Message>>,
        output: Vec<Listed>,
        end: Box<End>,
    },
}

/// A node at its end, next to what its deltas added up to.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Complete {
    Same,
    /// Only the words are the same, and they are left out here.
    SameWords(Box<Node>),
    Changed(Box<Node>),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Listed {
    Same(u32),
    Node(Box<StreamedNode>),
}

/// What the events so far add up to. Both servers follow it, so either can refer to it.
#[derive(Default)]
struct Known {
    nodes: BTreeMap<u32, Node>,
    messages: BTreeMap<u32, Message>,
    layout: Option<Native>,
    /// The number of the next frame, unless it says otherwise.
    seq: u64,
}

impl Known {
    fn shorten_frame(&mut self, frame: Frame, is_first: bool) -> ShortFrame {
        let Frame { seq, name, native } = frame;
        let expected = self.count(seq, is_first);
        let same_layout = native.is_some() && native == self.layout;
        if !same_layout && native.is_some() {
            self.layout.clone_from(&native);
        }
        ShortFrame {
            seq: (seq != expected).then_some(seq),
            name,
            native: native.filter(|_| !same_layout),
            same_layout,
        }
    }

    fn complete_frame(&mut self, frame: ShortFrame, is_first: bool) -> Frame {
        let ShortFrame {
            seq,
            name,
            mut native,
            same_layout,
        } = frame;
        let seq = seq.unwrap_or_else(|| self.expected(is_first));
        self.count(seq, is_first);
        if same_layout {
            native.clone_from(&self.layout);
        } else if native.is_some() {
            self.layout.clone_from(&native);
        }
        Frame { seq, name, native }
    }

    fn expected(&self, is_first: bool) -> u64 {
        self.seq.saturating_sub(u64::from(!is_first))
    }

    /// Notes the number of a frame, and returns the one that was expected.
    fn count(&mut self, seq: u64, is_first: bool) -> u64 {
        let expected = self.expected(is_first);
        self.seq = seq.saturating_add(1);
        expected
    }

    fn follow(&mut self, event: &EventKind) {
        match event {
            EventKind::MessageStart { id, message } | EventKind::MessageDone { id, message } => {
                self.messages.insert(id.0, (**message).clone());
            }
            EventKind::NodeStart { index, node } | EventKind::NodeDone { index, node } => {
                self.nodes.insert(*index, (**node).clone());
            }
            EventKind::NodeDelta { index, delta } => self.add(*index, delta),
            EventKind::NodeAmend {
                index,
                citations,
                logprobs,
            } => self.add(
                *index,
                &Delta::Text {
                    text: String::new(),
                    logprobs: logprobs.clone(),
                    citations: citations.clone(),
                },
            ),
            _ => {}
        }
    }

    fn has_messages(&self, messages: &[Message]) -> bool {
        self.messages.len() == messages.len()
            && (0..)
                .zip(messages)
                .all(|(id, message)| self.messages.get(&id) == Some(message))
    }

    fn add(&mut self, index: u32, delta: &Delta) {
        if let Some(node) = self.nodes.get_mut(&index) {
            apply_delta(node, delta);
        }
    }

    /// Shortens a complete node by what the other side can put back.
    fn shorten(&self, index: u32, node: Box<Node>) -> Complete {
        let Some(known) = self.nodes.get(&index) else {
            return Complete::Changed(node);
        };
        if *known == *node {
            return Complete::Same;
        }
        let mut rest = node.clone();
        take_deltas(&mut rest);
        match put_back(rest.clone(), known) == node {
            true => Complete::SameWords(rest),
            false => Complete::Changed(node),
        }
    }

    fn complete(&self, index: u32, node: Complete) -> Result<Box<Node>, Malformed> {
        let known = || {
            let known = self.nodes.get(&index);
            known.ok_or_else(|| Malformed(format!("the stream never started node {index}")))
        };
        Ok(match node {
            Complete::Same => Box::new(known()?.clone()),
            Complete::SameWords(rest) => put_back(rest, known()?),
            Complete::Changed(node) => node,
        })
    }
}

/// Gives `rest` the words of `known`.
fn put_back(mut rest: Box<Node>, known: &Node) -> Box<Node> {
    for delta in take_deltas(&mut known.clone()) {
        apply_delta(&mut rest, &delta);
    }
    rest
}

#[derive(Default)]
pub struct StreamEncoder {
    known: Known,
}

impl StreamEncoder {
    pub fn new() -> Self {
        Self::default()
    }

    fn wire(&mut self, event: StreamEvent, is_first: bool) -> Wire {
        let StreamEvent { frame, kind } = event;
        Wire {
            frame: frame.map(|frame| self.known.shorten_frame(frame, is_first)),
            kind: self.kind(kind),
        }
    }

    fn kind(&mut self, kind: EventKind) -> WireKind {
        match kind {
            EventKind::NodeDone { index, node } => {
                let short = self.known.shorten(index, node.clone());
                self.known.nodes.insert(index, *node);
                WireKind::NodeDone { index, node: short }
            }
            EventKind::Done {
                messages,
                output,
                end,
            } => {
                let list = |entry: StreamedNode| match entry.index {
                    Some(index) if self.known.nodes.get(&index) == Some(&entry.node) => {
                        Listed::Same(index)
                    }
                    _ => Listed::Node(Box::new(entry)),
                };
                WireKind::Done {
                    output: output.into_iter().map(list).collect(),
                    messages: (!self.known.has_messages(&messages)).then_some(messages),
                    end,
                }
            }
            kind => {
                self.known.follow(&kind);
                WireKind::Event(kind)
            }
        }
    }
}

impl EncodeStream for StreamEncoder {
    fn push(&mut self, events: Vec<StreamEvent>) -> Vec<WireFrame> {
        if events.is_empty() {
            return Vec::new();
        }
        let ends = |event: &StreamEvent| {
            matches!(event.kind, EventKind::Done { .. } | EventKind::Error { .. })
        };
        let name = events.iter().any(ends).then_some(Cow::Borrowed(END));
        let events = events.into_iter().enumerate();
        let events = events
            .map(|(at, event)| self.wire(event, at == 0))
            .collect();
        let data = serde_json::to_value(Batch { events }).expect("events are plain JSON");
        vec![WireFrame { name, data }]
    }
}

#[derive(Default)]
pub struct StreamDecoder {
    known: Known,
    ended: bool,
}

impl StreamDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    fn batch(&mut self, data: Value) -> Result<Vec<StreamEvent>, Malformed> {
        match parse(data)? {
            Pushed::Events(events) => events
                .into_iter()
                .enumerate()
                .map(|(at, event)| self.event(event, at == 0))
                .collect(),
            Pushed::Response(whole) => {
                self.ended = true;
                Ok(announce(whole.join()))
            }
        }
    }

    fn event(&mut self, wire: Wire, is_first: bool) -> Result<StreamEvent, Malformed> {
        let Wire { frame, kind } = wire;
        let frame = frame.map(|frame| self.known.complete_frame(frame, is_first));
        let kind = match kind {
            WireKind::Event(kind) => kind,
            WireKind::NodeDone { index, node } => EventKind::NodeDone {
                index,
                node: self.known.complete(index, node)?,
            },
            WireKind::Done {
                messages,
                output,
                end,
            } => {
                let entry = |listed| match listed {
                    Listed::Node(entry) => Ok(*entry),
                    Listed::Same(index) => Ok(StreamedNode {
                        index: Some(index),
                        node: *self.known.complete(index, Complete::Same)?,
                    }),
                };
                EventKind::Done {
                    output: output.into_iter().map(entry).collect::<Result<_, _>>()?,
                    messages: messages
                        .unwrap_or_else(|| self.known.messages.values().cloned().collect()),
                    end,
                }
            }
        };
        self.ended |= matches!(kind, EventKind::Done { .. } | EventKind::Error { .. });
        self.known.follow(&kind);
        Ok(StreamEvent { frame, kind })
    }

    fn broken(&mut self, code: &str, message: String) -> Vec<StreamEvent> {
        self.ended = true;
        let error = Box::new(ApiError {
            code: Some(code.into()),
            message: Some(message),
            ..ApiError::default()
        });
        vec![StreamEvent::new(EventKind::Error { error })]
    }
}

/// The shortest stream that says the same as a complete response.
fn announce(response: Response) -> Vec<StreamEvent> {
    let Response { head, output, end } = response;
    let entry = |node| StreamedNode { index: None, node };
    [
        EventKind::Start {
            head: Box::new(head),
        },
        EventKind::Done {
            messages: output.messages,
            output: output.nodes.into_iter().map(entry).collect(),
            end: Box::new(end),
        },
    ]
    .map(StreamEvent::new)
    .into()
}

impl DecodeStream for StreamDecoder {
    fn push(&mut self, _name: Option<&str>, data: Value) -> Vec<StreamEvent> {
        self.batch(data)
            .unwrap_or_else(|error| self.broken("invalid_upstream_response", error.0))
    }

    fn finish(&mut self) -> Vec<StreamEvent> {
        if self.ended {
            return Vec::new();
        }
        let message = "the upstream closed the stream before its end";
        self.broken("upstream_stream_interrupted", message.into())
    }
}
