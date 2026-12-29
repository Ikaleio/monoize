//! The Images API of OpenRouter. The gateway only calls it, so there are no clients.

use super::ask::{Ask, Turn, lose, name_of, unsupported};
use super::picture::write_address;
use super::{Body, Operation, answer, options};
use crate::urp::{
    ApiError, Kind, Losses, MediaUse, Medium, Protocol, Request, Response, Unsupported,
    codec::value::Put,
    codec::{Malformed, Upstream},
};
use serde_json::{Map, Value};

const ORIGIN: Protocol = Protocol::OpenrouterImage;

pub type StreamDecoder = super::stream::StreamDecoder<true>;

const OPTIONS: &[&str] = &[
    "n",
    "size",
    "aspect_ratio",
    "resolution",
    "quality",
    "background",
    "output_format",
    "output_compression",
    "response_format",
    "frame_count",
    "frame_duration_ms",
];

pub fn decode_error(body: Value) -> ApiError {
    answer::decode_error(ORIGIN, body)
}

pub fn encode_request(
    request: Request,
    _upstream: &Upstream<'_>,
    losses: &mut Losses,
) -> Result<Body, Unsupported> {
    let Ask {
        model,
        nodes,
        mut options,
        stream,
        seed,
        max_output_tokens,
        temperature,
        top_p,
        session,
        user,
        safety_identifier,
        extra,
        // No client speaks this protocol.
        layout: _,
    } = Ask::of(request, ORIGIN, losses)?;
    lose(
        losses,
        &[
            (max_output_tokens.is_some(), "max_output_tokens"),
            (temperature.is_some(), "temperature"),
            (top_p.is_some(), "top_p"),
            (safety_identifier.is_some(), "safety_identifier"),
        ],
    );
    let mut turn = Turn::of_user(nodes, ORIGIN, losses)?;
    let mut object = Map::new();
    object.put("model", model);
    object.put_some("prompt", turn.prompt());
    // Only OpenAI has a word for the default size.
    options.size.take_if(|size| size == "auto");
    options::write(&options, OPTIONS, &mut object, losses);
    object.put_some("stream", stream.filter(|stream| *stream));
    object.put_some("seed", seed);
    object.put_some("session_id", session);
    object.put_some("user", user);
    let mut references = Vec::new();
    for node in turn.media {
        let Kind::Media(media) = &node.kind else {
            return Err(unsupported(ORIGIN, "a native part"));
        };
        let markup = match (media.medium, media.purpose) {
            (Medium::Image, MediaUse::EditMarkup) => true,
            (Medium::Image, MediaUse::Content | MediaUse::Markdown | MediaUse::EditBase) => false,
            _ => return Err(unsupported(ORIGIN, name_of(media))),
        };
        let mut address = Map::new();
        address.put("url", write_address(node, ORIGIN)?);
        let mut reference = Map::new();
        reference.put("type", "image_url");
        reference.put("image_url", address);
        if !markup {
            references.push(reference);
        } else if object
            .insert("markup".to_owned(), reference.into())
            .is_some()
        {
            return Err(unsupported(ORIGIN, "several image markups"));
        }
    }
    let operation = match references.is_empty() {
        true => Operation::Generation,
        false => Operation::Edit,
    };
    if !references.is_empty() {
        object.put("input_references", references);
    }
    object.extend(extra);
    Ok(Body::Json {
        operation,
        value: Value::Object(object),
    })
}

pub fn decode_response(body: Value) -> Result<Response, Malformed> {
    answer::decode(ORIGIN, body)
}
