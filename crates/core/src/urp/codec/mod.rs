//! Translates between URP and the wire protocols.
//!
//! Every protocol has a module with the same entry points:
//!
//! - `decode_request(Value) -> Result<Request, Malformed>`
//! - `encode_request(Request, &Upstream, &mut Losses) -> Result<Value, Unsupported>`
//! - `decode_response(Value) -> Result<Response, Malformed>`
//! - `encode_response(Response, &Client, &mut Losses) -> Result<Value, Unsupported>`
//! - `decode_error(Value) -> ApiError` and `encode_error(ApiError) -> (u16, Value)`, for the answer
//!   to a request that failed. The number is its HTTP status, which protocols do not agree on.
//! - `StreamDecoder::new()`, a [`DecodeStream`]
//! - `StreamEncoder::new(&Client)`, an [`EncodeStream`]
//!
//! - A decoder keeps what it cannot read. A control stays in a layout, and conversation content
//!   becomes an opaque node. It looks at every member that it cannot do without before it takes
//!   the first one, so that no object is left half read.
//! - An encoder consumes the typed value, because its texts can be large. It writes a message of its
//!   own protocol as it arrived, and groups all other nodes by the rules of the protocol.
//! - An encoder destructures every typed struct without `..`. A new field then does not compile
//!   until the encoder writes it or lists it as a loss.

mod adapt;
pub mod chat;
mod context;
mod deferred;
mod effort;
mod failure;
pub mod gemini;
pub mod images;
pub(super) mod media;
pub mod messages;
mod openai;
pub mod responses;
mod schema;
pub(super) mod seal;
pub(super) mod search;
pub mod stream;
mod usage;
mod value;

use super::{
    CacheBreakpoint, EventKind, Kind, Node, Opaque, OpaqueLevel, Protocol, Reader, Request, Role,
    StreamEvent,
};
use crate::error::AppError;
use crate::urp::{
    ChatDialect, capabilities::ResolvedModelCapabilities, reasoning::ReasoningBudgetTiers,
};
use axum::http::StatusCode;
use serde_json::Value;
use std::borrow::Cow;
use value::{exactly, string};

/// What an encoder has to know about the model that gets the request.
#[derive(Debug, Clone, Copy)]
pub struct Upstream<'a> {
    /// The vendor behind a Chat endpoint. No other protocol reads it.
    pub dialect: ChatDialect,
    pub capabilities: &'a ResolvedModelCapabilities,
    /// Token budgets of the effort levels, unless the capabilities name their own.
    pub budgets: &'a ReasoningBudgetTiers,
}

/// What an encoder has to know about the client that gets the response.
#[derive(Debug, Clone, Copy)]
pub struct Client<'a> {
    /// The request as the client sent it. Responses repeats its controls in the answer, and a Chat
    /// stream reports usage only when the client asked for it.
    pub request: &'a Request,
    /// The model name that the client knows.
    pub model: &'a str,
    /// Names the request in the error events of Messages. No other protocol reads it.
    pub request_id: Option<&'a str>,
    /// Whether a Chat answer repeats its reasoning in `reasoning_content`. No other protocol reads
    /// it.
    pub reasoning_content: ReasoningCopy,
    /// Whether to show citations of a translated search as Markdown links in Responses.
    pub responses_search_links: bool,
    /// Whether state of another protocol goes to the client in an envelope that names its issuer. A
    /// key can turn that off, and then gets the bare state.
    pub envelopes: bool,
    /// Whether the client is on a socket, where an error frame of Responses names its status. No
    /// other protocol reads it.
    pub on_socket: bool,
}

impl<'a> Client<'a> {
    pub fn new(request: &'a Request, model: &'a str) -> Self {
        Self {
            request,
            model,
            request_id: None,
            reasoning_content: ReasoningCopy::No,
            responses_search_links: false,
            envelopes: true,
            on_socket: false,
        }
    }

    /// What an envelope says about `model`, which answered. `None` when there are no envelopes.
    fn issuer<'b>(&self, model: &'b str) -> Option<&'b str> {
        self.envelopes.then_some(model)
    }
}

/// Some Chat clients only read reasoning from `reasoning_content`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ReasoningCopy {
    /// Only where the upstream wrote that member itself.
    #[default]
    No,
    /// The raw text of every thought, or its summary when it has no raw text.
    Always,
    /// Like `Always`, but only for a thought that has a summary.
    WithSummary,
}

/// Reads a stream, one native frame at a time.
pub trait DecodeStream {
    /// The events of one frame. Transforms and the encoder get them as one batch.
    fn push(&mut self, name: Option<&str>, data: Value) -> Vec<StreamEvent>;

    /// Called when the upstream closed the connection. A stream that did not end yet breaks here.
    fn finish(&mut self) -> Vec<StreamEvent>;
}

/// Whether an event brings output that URP has no kind for: sound that belongs to no item, or a
/// piece of another answer than the first. A client of the same protocol gets it as it came.
pub fn has_native_output(event: &StreamEvent) -> bool {
    if let EventKind::Opaque {
        origin: Protocol::Responses,
        name,
        ..
    } = &event.kind
    {
        return responses::is_sound(name);
    }
    let native = event.frame.as_ref().and_then(|frame| frame.native.as_ref());
    native.is_some_and(|native| chat::has_other_answer(native) || gemini::has_other_answer(native))
}

/// Whether the frame of an event says that the answer is complete. The nodes of Chat and Gemini are
/// still open then, because only the end of the connection closes them.
pub fn ends_answer(event: &StreamEvent) -> bool {
    let native = event.frame.as_ref().and_then(|frame| frame.native.as_ref());
    native.is_some_and(|native| {
        let chat = native.layout(Protocol::ChatCompletion);
        let gemini = native.layout(Protocol::Gemini);
        chat.is_some_and(chat::is_ending) || gemini.is_some_and(gemini::is_ending)
    })
}

/// Writes a stream.
pub trait EncodeStream {
    /// The native frames for the events of one batch, which can be none.
    fn push(&mut self, events: Vec<StreamEvent>) -> Vec<WireFrame>;
}

/// One native frame. The transport adds its own envelope, such as `event:` lines or `[DONE]`.
#[derive(Debug, Clone, PartialEq)]
pub struct WireFrame {
    /// The event name of a protocol that has them.
    pub name: Option<Cow<'static, str>>,
    pub data: Value,
}

/// A body that is not a request or a response of its protocol. The client sees the text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Malformed(pub String);

impl From<Malformed> for AppError {
    fn from(error: Malformed) -> Self {
        AppError::new(StatusCode::BAD_REQUEST, "invalid_request", error.0)
    }
}

impl Malformed {
    fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }
}

/// Reads the `cache_control` marker that Messages defined and Chat vendors copied.
fn cache_control(reader: &mut Reader) -> Option<CacheBreakpoint> {
    if reader.peek("cache_control")?.get("type")? != "ephemeral" {
        return None;
    }
    reader.object("cache_control", |marker| {
        let _ = marker.take("type", exactly("ephemeral"));
        CacheBreakpoint {
            ttl: marker.take("ttl", string),
            managed: false,
        }
    })
}

fn write_cache_control(cache: &CacheBreakpoint) -> Value {
    let mut marker = serde_json::json!({"type": "ephemeral"});
    if let Some(ttl) = &cache.ttl {
        marker["ttl"] = Value::from(ttl.as_str());
    }
    marker
}

/// Keeps an object that URP has no kind for. A marker that the node can hold completely moves out
/// of the body, so that rules on markers see it.
fn opaque(origin: Protocol, role: Role, level: OpaqueLevel, name: &str, mut body: Value) -> Node {
    let mut cache = None;
    if let Value::Object(object) = &mut body
        && let Some(Value::Object(marker)) = object.get("cache_control")
        && marker.get("type").is_some_and(|kind| kind == "ephemeral")
        && marker
            .iter()
            .all(|(key, value)| key == "type" || (key == "ttl" && value.is_string()))
    {
        let ttl = marker.get("ttl").and_then(Value::as_str);
        cache = Some(CacheBreakpoint {
            ttl: ttl.map(str::to_owned),
            managed: false,
        });
        object.shift_remove("cache_control");
    }
    let mut node = Node::new(
        role,
        Kind::Opaque(Opaque {
            origin,
            level,
            name: name.to_owned(),
            body,
            notice: false,
        }),
    );
    node.cache = cache;
    node
}

fn write_opaque(opaque: Opaque, cache: Option<&CacheBreakpoint>) -> Value {
    let mut body = opaque.body;
    if let (Value::Object(object), Some(cache)) = (&mut body, cache) {
        object.insert("cache_control".into(), write_cache_control(cache));
    }
    body
}
