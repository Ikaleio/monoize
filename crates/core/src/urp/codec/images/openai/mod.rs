//! The OpenAI Images API, which xAI, Azure and Vercel speak too.

mod encode;
mod reply;
mod request;
mod stream_encode;

pub use encode::encode_request;
pub use reply::{encode_error, encode_response, missing_image};
pub use request::{decode_form, decode_request};
pub use stream_encode::StreamEncoder;

use super::{Operation, answer};
use crate::urp::{ApiError, Layout, MediaUse, Protocol, Request, Response, codec::Malformed};
use serde_json::Value;

pub(super) const ORIGIN: Protocol = Protocol::OpenaiImage;

pub type StreamDecoder = super::stream::StreamDecoder<false>;

pub fn decode_response(body: Value) -> Result<Response, Malformed> {
    answer::decode(ORIGIN, body)
}

pub fn decode_error(body: Value) -> ApiError {
    answer::decode_error(ORIGIN, body)
}

/// The operation that a client asked for.
pub fn operation(request: &Request) -> Operation {
    let native = request.native.as_ref();
    match native
        .and_then(|native| native.layout(ORIGIN))
        .is_some_and(edits)
    {
        true => Operation::Edit,
        false => Operation::Generation,
    }
}

/// The member of a request layout that tells an edit. It stands for the endpoint.
const EDIT: &str = "/v1/images/edits";

fn edits(layout: &Layout) -> bool {
    layout.is_typed(EDIT)
}

/// The members that hold pictures. xAI has `image` for a single one.
const PICTURES: [&str; 4] = ["images", "image", "mask", "markup"];

/// Members of a request that hold words, next to its options.
pub(super) const WORDS: [&str; 4] = ["model", "prompt", "user", "safety_identifier"];

/// The name of a picture without the brackets that a form puts behind a repeated one.
pub(super) fn slot(name: &str) -> &str {
    name.strip_suffix("[]").unwrap_or(name)
}

/// `None` for a name that holds no picture.
pub(super) fn purpose_of(name: &str) -> Option<MediaUse> {
    match slot(name) {
        "images" | "image" => Some(MediaUse::Content),
        "mask" => Some(MediaUse::EditMask),
        "markup" => Some(MediaUse::EditMarkup),
        _ => None,
    }
}
