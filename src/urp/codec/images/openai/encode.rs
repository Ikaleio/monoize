//! Writes a request.

use super::request::ADDRESSES;
use super::{ORIGIN, PICTURES, edits};
use crate::urp::{
    ImageGenerationOptions, Kind, Losses, Media, MediaUse, Medium, Node, Protocol, Request, Source,
    Unsupported,
    codec::Upstream,
    codec::images::ask::{Ask, Turn, lose, name_of, unsupported},
    codec::images::form::{self, FormField, FormValue},
    codec::images::picture::write_address,
    codec::images::{Body, Operation, options},
    codec::value::{Object, Put},
};
use serde_json::{Map, Value};

const OPTIONS: &[&str] = &[
    "n",
    "size",
    "quality",
    "complexity",
    "style",
    "background",
    "moderation",
    "input_fidelity",
    "output_format",
    "output_compression",
    "partial_images",
    "frame_count",
    "frame_duration_ms",
    "svg",
];

/// Options that only some providers of this protocol have. A client of another protocol does not
/// know whether this one does.
const VENDOR_OPTIONS: &[&str] = &["aspect_ratio", "resolution", "response_format"];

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
        layout,
    } = Ask::of(request, ORIGIN, losses)?;
    let native = layout.is_some();
    let layout = layout.unwrap_or_default();
    let mut turn = Turn::of_user(nodes, ORIGIN, losses)?;
    lose(
        losses,
        &[
            (seed.is_some() && !native, "seed"),
            (max_output_tokens.is_some(), "max_output_tokens"),
            (temperature.is_some(), "temperature"),
            (top_p.is_some(), "top_p"),
            (session.is_some(), "session"),
        ],
    );
    let mut object = Map::new();
    object.put("model", model);
    object.put_some("prompt", turn.prompt());
    write_options(options, native, &mut object, losses);
    // Some providers do not know the member, and none needs it for the default.
    let stream = stream.filter(|stream| *stream || layout.is_typed("stream"));
    object.put_some("stream", stream);
    object.put_some("seed", seed.filter(|_| native));
    object.put_some("user", user);
    object.put_some("safety_identifier", safety_identifier);
    let mut pictures = turn.media;
    lead_with_base(&mut pictures);
    if form::is_form(&layout) && pictures.iter().all(is_file) {
        let files = write_files(pictures)?;
        let order: Vec<_> = layout.tokens(form::ORDER).map(str::to_owned).collect();
        let mut body = layout.fill(object);
        body.extend(extra);
        let order = order.iter().map(String::as_str);
        return Ok(Body::Form(form::join(body, files, order)));
    }
    // The client can send pictures to the endpoint for generations, where some providers take them.
    let generates = PICTURES.iter().any(|name| layout.get(name).is_some());
    let operation = match edits(&layout) || !(generates || pictures.is_empty()) {
        true => Operation::Edit,
        false => Operation::Generation,
    };
    write_pictures(pictures, layout.is_typed("image"), &mut object)?;
    let mut body = layout.fill(object);
    body.extend(extra);
    Ok(Body::Json {
        operation,
        value: Value::Object(body),
    })
}

/// Other protocols can name a ratio and a resolution, and this one only has the size in pixels.
fn write_options(
    mut options: ImageGenerationOptions,
    native: bool,
    object: &mut Object,
    losses: &mut Losses,
) {
    if native {
        return options::write(
            &options,
            &[OPTIONS, VENDOR_OPTIONS].concat(),
            object,
            losses,
        );
    }
    if let Some(size) = options.pixel_size() {
        options.size = Some(size);
        options.aspect_ratio = None;
        options.resolution = None;
    }
    // The bytes are the default.
    options
        .response_format
        .take_if(|format| format == "b64_json");
    options::write(&options, OPTIONS, object, losses);
}

/// A mask belongs to the first image.
fn lead_with_base(pictures: &mut [Node]) {
    let uses =
        |node: &Node, purpose| matches!(&node.kind, Kind::Media(media) if media.purpose == purpose);
    if !pictures.iter().any(|node| uses(node, MediaUse::EditMask)) {
        return;
    }
    if let Some(base) = pictures
        .iter()
        .position(|node| uses(node, MediaUse::EditBase))
    {
        pictures[..=base].rotate_right(1);
    }
}

/// The member that holds a picture, by its purpose.
fn member_of(media: &Media) -> Result<&'static str, Unsupported> {
    match (media.medium, media.purpose) {
        (Medium::Image, MediaUse::Content | MediaUse::Markdown | MediaUse::EditBase) => {
            Ok("images")
        }
        (Medium::Image, MediaUse::EditMask) => Ok("mask"),
        (Medium::Image, MediaUse::EditMarkup) => Ok("markup"),
        (Medium::Image, MediaUse::EditMaskWhite) => {
            Err(unsupported(ORIGIN, "an image mask without transparency"))
        }
        _ => Err(unsupported(ORIGIN, name_of(media))),
    }
}

/// `single` tells that the client had a member for one image.
fn write_pictures(
    pictures: Vec<Node>,
    single: bool,
    object: &mut Object,
) -> Result<(), Unsupported> {
    let mut images = Vec::new();
    for node in pictures {
        let (member, value) = match node.kind {
            Kind::Opaque(opaque) => (opaque.name, opaque.body),
            Kind::Media(ref media) => (member_of(media)?.to_owned(), write_reference(node)?.into()),
            _ => return Err(unsupported(ORIGIN, "a native part")),
        };
        if member == "images" {
            images.push(value);
        } else if object.insert(member, value).is_some() {
            return Err(unsupported(ORIGIN, "several image masks"));
        }
    }
    match images.len() {
        0 => {}
        1 if single => object.put_some("image", images.pop()),
        _ => object.put("images", images),
    }
    Ok(())
}

fn write_reference(mut node: Node) -> Result<Object, Unsupported> {
    let layout = node.take_layout(ORIGIN);
    let mut object = Map::new();
    match &mut node.kind {
        Kind::Media(media) => match &mut media.source {
            // The OpenAI protocols share one file storage.
            Source::File { id, scope }
                if matches!(
                    scope.protocol,
                    ORIGIN | Protocol::Responses | Protocol::ChatCompletion
                ) =>
            {
                object.put("file_id", std::mem::take(id));
            }
            _ => {
                let mut names = ADDRESSES.into_iter();
                let name = names.find(|name| layout.is_typed(name));
                let address = write_address(node, ORIGIN)?;
                object.put(name.unwrap_or(ADDRESSES[0]), address);
            }
        },
        _ => return Err(unsupported(ORIGIN, "a native part")),
    }
    Ok(layout.fill(object))
}

/// Whether a picture can be a file of a form. A remote one cannot.
fn is_file(node: &Node) -> bool {
    match &node.kind {
        Kind::Media(media) => matches!(media.source, Source::Inline { .. }),
        _ => true,
    }
}

fn write_files(pictures: Vec<Node>) -> Result<Vec<FormField>, Unsupported> {
    let is_image =
        |node: &&Node| matches!(&node.kind, Kind::Media(media) if member_of(media) == Ok("images"));
    let image = match pictures.iter().filter(is_image).count() {
        1 => "image",
        _ => "image[]",
    };
    let mut fields = Vec::with_capacity(pictures.len());
    for (index, mut node) in pictures.into_iter().enumerate() {
        let native = node.layout(ORIGIN).is_some();
        let layout = node.take_layout(ORIGIN);
        let field = match node.kind {
            Kind::Opaque(opaque) => FormField {
                name: opaque.name,
                value: write_part(opaque.body),
            },
            Kind::Media(media) => {
                let name = match member_of(&media)? {
                    "images" => image,
                    name => name,
                };
                let Media {
                    source: Source::Inline { data },
                    filename,
                    media_type,
                    ..
                } = *media
                else {
                    return Err(unsupported(ORIGIN, "a remote picture in a form"));
                };
                // The provider reads a part without a file name as text.
                let new_name = || (!native).then(|| format!("image-{index}"));
                let named = !native || layout.is_typed("media_type");
                FormField {
                    name: name.to_owned(),
                    value: FormValue::File {
                        filename: filename.or_else(new_name),
                        media_type: media_type.filter(|_| named),
                        data,
                    },
                }
            }
            _ => return Err(unsupported(ORIGIN, "a native part")),
        };
        fields.push(field);
    }
    Ok(fields)
}

/// Writes a part that no picture came from.
fn write_part(body: Value) -> FormValue {
    let text = |value: Option<Value>| match value {
        Some(Value::String(text)) => Some(text),
        _ => None,
    };
    match body {
        Value::Object(mut part) => FormValue::File {
            filename: text(part.shift_remove("filename")),
            media_type: text(part.shift_remove("media_type")),
            data: text(part.shift_remove("data")).unwrap_or_default(),
        },
        Value::String(text) => FormValue::Text(text),
        other => FormValue::Text(other.to_string()),
    }
}
