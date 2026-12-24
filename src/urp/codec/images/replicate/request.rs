//! Writes a request.

use super::ORIGIN;
use crate::urp::{
    ImageGenerationOptions, Kind, Losses, MediaUse, Medium, Node, Request, Role, Unsupported,
    codec::Upstream,
    codec::images::ask::{Ask, Turn, lose, name_of, unsupported},
    codec::images::picture::write_address,
    codec::images::{Body, Operation, options},
    codec::value::{Object, Put},
};
use serde_json::{Map, Value};

/// Every model has inputs of its own.
struct Schema {
    /// How the name of the model starts.
    model: &'static str,
    pictures: Pictures,
    options: &'static [&'static str],
    /// Takes the size in place of the ratio, and has its own name for the number of images.
    openai: bool,
}

/// The input that takes pictures.
enum Pictures {
    One(&'static str),
    List(&'static str),
    /// The gateway does not know the model, so it fills every usual input. Replicate ignores the
    /// ones that a model does not have.
    Any,
}

const FLUX: &[&str] = &["aspect_ratio", "resolution", "output_format"];

const SCHEMAS: [Schema; 5] = [
    Schema {
        model: "openai/gpt-image",
        pictures: Pictures::List("input_images"),
        options: &[
            "aspect_ratio",
            "quality",
            "background",
            "moderation",
            "output_format",
            "output_compression",
        ],
        openai: true,
    },
    Schema {
        model: "google/nano-banana",
        pictures: Pictures::List("image_input"),
        options: FLUX,
        openai: false,
    },
    Schema {
        model: "black-forest-labs/flux-2",
        pictures: Pictures::List("input_images"),
        options: FLUX,
        openai: false,
    },
    Schema {
        model: "black-forest-labs/flux-kontext",
        pictures: Pictures::One("input_image"),
        options: FLUX,
        openai: false,
    },
    Schema {
        model: "",
        pictures: Pictures::Any,
        options: FLUX,
        openai: false,
    },
];

const SINGLES: [&str; 2] = ["image", "input_image"];
const LISTS: [&str; 3] = ["image_input", "input_images", "reference_images"];

pub fn encode_request(
    request: Request,
    _upstream: &Upstream<'_>,
    losses: &mut Losses,
) -> Result<Body, Unsupported> {
    let Ask {
        model,
        nodes,
        options,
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
            (session.is_some(), "session"),
            (user.is_some(), "user"),
            (safety_identifier.is_some(), "safety_identifier"),
        ],
    );
    let mut instructions = Turn::default();
    let mut turn = Turn::default();
    for node in nodes {
        match node.role {
            Role::System | Role::Developer => instructions.add(node, ORIGIN, losses)?,
            _ => turn.add(node, ORIGIN, losses)?,
        }
    }
    let mut input = Map::new();
    input.put_some("system_prompt", instructions.prompt());
    input.put_some("prompt", turn.prompt());
    let known = SCHEMAS
        .iter()
        .find(|schema| model.starts_with(schema.model));
    let schema = known.unwrap_or(&SCHEMAS[SCHEMAS.len() - 1]);
    let media = instructions.media.into_iter().chain(turn.media);
    let operation = write_media(media, &schema.pictures, &mut input)?;
    write_options(options, schema, &mut input, losses)?;
    input.put_some("max_tokens", max_output_tokens);
    input.put_some("max_new_tokens", max_output_tokens);
    input.put_some("temperature", temperature.map(Value::Number));
    input.put_some("top_p", top_p.map(Value::Number));
    input.put_some("seed", seed);
    let mut body = Map::new();
    // Any other model has a path of its own.
    if model.contains(':') && !model.starts_with("deployment:") {
        body.put("version", model);
    }
    body.put_some("stream", stream.filter(|stream| *stream));
    add_extra(extra, &mut body, &mut input);
    body.put("input", input);
    Ok(Body::Json {
        operation,
        value: Value::Object(body),
    })
}

/// The members of an operator are inputs of the model, apart from the few that Replicate reads.
fn add_extra(extra: Object, body: &mut Object, input: &mut Object) {
    for (name, value) in extra {
        match (name.as_str(), value) {
            ("input", Value::Object(members)) => input.extend(members),
            ("version" | "webhook" | "webhook_events_filter", value) => body.put(&name, value),
            (_, value) => input.put(&name, value),
        }
    }
}

fn write_media(
    media: impl Iterator<Item = Node>,
    pictures: &Pictures,
    input: &mut Object,
) -> Result<Operation, Unsupported> {
    let mut images: Vec<Value> = Vec::new();
    for node in media {
        let Kind::Media(media) = &node.kind else {
            return Err(unsupported(ORIGIN, "a native part"));
        };
        let member = match (media.medium, media.purpose) {
            (Medium::Image, MediaUse::Content | MediaUse::Markdown | MediaUse::EditBase) => None,
            (Medium::Audio, _) => Some("audio"),
            (Medium::Document, _) => Some("file"),
            _ => return Err(unsupported(ORIGIN, name_of(media))),
        };
        let address = write_address(node, ORIGIN)?;
        match member {
            None => images.push(address.into()),
            Some(member) if input.contains_key(member) => {
                return Err(unsupported(ORIGIN, "several files"));
            }
            Some(member) => input.put(member, address),
        }
    }
    if images.is_empty() {
        return Ok(Operation::Generation);
    }
    match pictures {
        Pictures::List(name) => input.put(name, images),
        Pictures::One(name) if images.len() == 1 => input.put_some(name, images.pop()),
        Pictures::One(_) => return Err(unsupported(ORIGIN, "several images")),
        Pictures::Any => {
            if let [image] = images.as_slice() {
                SINGLES
                    .iter()
                    .for_each(|name| input.put(name, image.clone()));
            }
            LISTS
                .iter()
                .for_each(|name| input.put(name, images.clone()));
        }
    }
    Ok(Operation::Edit)
}

fn write_options(
    mut options: ImageGenerationOptions,
    schema: &Schema,
    input: &mut Object,
    losses: &mut Losses,
) -> Result<(), Unsupported> {
    if schema.openai {
        options.aspect_ratio = options.size.take().or(options.aspect_ratio);
        input.put_some("number_of_images", options.n.take());
    } else if options.output_format.as_deref() == Some("jpeg") {
        options.output_format = Some("jpg".to_owned());
    }
    // The other models make one image, and each has a name of its own for more.
    if options.n.take().is_some_and(|count| count > 1) {
        return Err(unsupported(ORIGIN, "several images"));
    }
    // The delivery by address is the default.
    options.response_format = None;
    options::write(&options, schema.options, input, losses);
    Ok(())
}
