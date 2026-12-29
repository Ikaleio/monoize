//! The options of an image request. The protocol keeps them in two places: `imageConfig`, and the
//! newer `responseFormat.image` with names of its own for the same values.

use super::names::ProtoNames;
use crate::urp::{
    ImageGenerationOptions, Layout, Losses, Owner, Reader,
    capabilities::ResolvedModelCapabilities,
    codec::value::{Object, Put, token},
};
use serde_json::Map;

/// Ratios with their names in `responseFormat`. Only some models accept the last four.
const RATIOS: [(u32, u32, &str); 14] = [
    (1, 1, "ASPECT_RATIO_ONE_BY_ONE"),
    (2, 3, "ASPECT_RATIO_TWO_BY_THREE"),
    (3, 2, "ASPECT_RATIO_THREE_BY_TWO"),
    (3, 4, "ASPECT_RATIO_THREE_BY_FOUR"),
    (4, 3, "ASPECT_RATIO_FOUR_BY_THREE"),
    (4, 5, "ASPECT_RATIO_FOUR_BY_FIVE"),
    (5, 4, "ASPECT_RATIO_FIVE_BY_FOUR"),
    (9, 16, "ASPECT_RATIO_NINE_BY_SIXTEEN"),
    (16, 9, "ASPECT_RATIO_SIXTEEN_BY_NINE"),
    (21, 9, "ASPECT_RATIO_TWENTY_ONE_BY_NINE"),
    (1, 4, "ASPECT_RATIO_ONE_BY_FOUR"),
    (4, 1, "ASPECT_RATIO_FOUR_BY_ONE"),
    (1, 8, "ASPECT_RATIO_ONE_BY_EIGHT"),
    (8, 1, "ASPECT_RATIO_EIGHT_BY_ONE"),
];
const COMMON_RATIOS: usize = 10;

const SIZES: [(&str, &str); 5] = [
    ("512", "IMAGE_SIZE_FIVE_TWELVE"),
    ("1K", "IMAGE_SIZE_ONE_K"),
    ("2K", "IMAGE_SIZE_TWO_K"),
    ("4K", "IMAGE_SIZE_FOUR_K"),
    ("8K", "IMAGE_SIZE_EIGHT_K"),
];

/// The longest edge that a size covers in any ratio.
const EDGES: [(&str, u32); 4] = [("512", 792), ("1K", 1584), ("2K", 3168), ("4K", u32::MAX)];

const FORMATS: [(&str, &str); 2] = [("png", "IMAGE_PNG"), ("jpeg", "IMAGE_JPEG")];
const DELIVERIES: [(&str, &str); 2] = [("url", "URI"), ("b64_json", "INLINE")];

fn typed_name(names: &[(&str, &str)], native: &str) -> String {
    let known = names.iter().find(|(_, name)| *name == native);
    known.map_or(native, |(typed, _)| typed).to_owned()
}

fn native_name(names: &[(&str, &str)], typed: &str) -> Option<String> {
    let known = names.iter().find(|(name, _)| *name == typed);
    known.map(|(_, native)| (*native).to_owned())
}

fn read_ratio(native: &str) -> String {
    let known = RATIOS.iter().find(|(_, _, name)| *name == native);
    known.map_or_else(|| native.to_owned(), |(w, h, _)| format!("{w}:{h}"))
}

fn write_ratio(typed: &str) -> Option<String> {
    let known = RATIOS.iter().find(|(w, h, _)| typed == format!("{w}:{h}"));
    known.map(|(_, _, name)| (*name).to_owned())
}

fn same(value: &str) -> Option<String> {
    Some(value.to_owned())
}

struct Member {
    name: &'static str,
    field: fn(&mut ImageGenerationOptions) -> &mut Option<String>,
    read: fn(&str) -> String,
    /// `None` for a value that the protocol has no name for.
    write: fn(&str) -> Option<String>,
}

const CONFIG: [Member; 4] = [
    Member {
        name: "aspectRatio",
        field: |options| &mut options.aspect_ratio,
        read: str::to_owned,
        write: same,
    },
    Member {
        name: "imageSize",
        field: |options| &mut options.resolution,
        read: str::to_owned,
        write: same,
    },
    Member {
        name: "task",
        field: |options| &mut options.task,
        read: str::to_owned,
        write: same,
    },
    Member {
        name: "background",
        field: |options| &mut options.background,
        read: str::to_ascii_lowercase,
        write: |typed| Some(typed.to_ascii_uppercase()),
    },
];

/// The members of `responseFormat.image`. The first ones also exist in `imageConfig`, which every
/// model accepts, so they go here only where the client wrote them here.
const FORMAT: [Member; 4] = [
    Member {
        name: "aspectRatio",
        field: |options| &mut options.aspect_ratio,
        read: read_ratio,
        write: write_ratio,
    },
    Member {
        name: "imageSize",
        field: |options| &mut options.resolution,
        read: |native| typed_name(&SIZES, native),
        write: |typed| native_name(&SIZES, typed),
    },
    Member {
        name: "mimeType",
        field: |options| &mut options.output_format,
        read: |native| typed_name(&FORMATS, native),
        write: |typed| native_name(&FORMATS, typed),
    },
    Member {
        name: "delivery",
        field: |options| &mut options.response_format,
        read: |native| typed_name(&DELIVERIES, native),
        write: |typed| native_name(&DELIVERIES, typed),
    },
];
const SHARED: usize = 2;

fn read_members(members: &[Member], reader: &mut Reader, options: &mut ImageGenerationOptions) {
    for member in members {
        let field = (member.field)(options);
        // A value in both places is a mistake of the client, which the provider reports.
        if field.is_none() {
            *field = reader.take_spelled(&reader.name(member.name), |value| {
                token(value).map(|(native, spelling)| ((member.read)(&native), spelling))
            });
        }
    }
}

/// Reads `imageConfig` of the generation config.
pub(super) fn read_config(config: &mut Reader) -> Option<ImageGenerationOptions> {
    let mut options = ImageGenerationOptions::default();
    config
        .object(&config.name("imageConfig"), |image| {
            read_members(&CONFIG, image, &mut options)
        })
        .map(|()| options)
}

/// Reads `image` of the response format on top of what `imageConfig` said.
pub(super) fn read_format(format: &mut Reader, options: &mut Option<ImageGenerationOptions>) {
    let mut both = options.clone().unwrap_or_default();
    let read = format.object("image", |image| read_members(&FORMAT, image, &mut both));
    if read.is_some() {
        *options = Some(both);
    }
}

fn write_members(
    members: &[Member],
    options: &mut ImageGenerationOptions,
    layout: Option<&Layout>,
    losses: &mut Losses,
) -> Object {
    let mut object = Map::new();
    for member in members {
        let Some(value) = (member.field)(options).take() else {
            continue;
        };
        let name = layout.map_or(member.name.into(), |layout| layout.name(member.name));
        let native = layout
            .and_then(|layout| layout.token(&name, |native| (member.read)(native) == value))
            .map(str::to_owned);
        // The client may know a value that the gateway does not.
        let unknown = || layout.is_some().then(|| value.clone());
        match native.or_else(|| (member.write)(&value)).or_else(unknown) {
            Some(native) => object.put(member.name, native),
            None => losses.add(Owner::Request, None, "image_generation"),
        }
    }
    object
}

/// Writes the options into the generation config and its `responseFormat`. `layout` is how the
/// request wrote the generation config.
pub(super) fn write(
    mut options: ImageGenerationOptions,
    caps: &ResolvedModelCapabilities,
    layout: &Layout,
    (config, format): (&mut Object, &mut Object),
    losses: &mut Losses,
) {
    if let Some(size) = options.size.take().as_deref().and_then(dimensions) {
        let ratio = || Some(fit_ratio(size, caps));
        options.aspect_ratio = options.aspect_ratio.or_else(ratio);
        options.resolution = options.resolution.or_else(|| fit_size(size, caps));
    }
    let old = layout.nested(&layout.name("imageConfig"));
    let new = layout
        .nested(&layout.name("responseFormat"))
        .and_then(|format| format.nested("image"));
    let (shared, own) = FORMAT.split_at(SHARED);
    let mut image = write_members(own, &mut options, new, losses);
    if let Some(new) = new {
        for member in shared
            .iter()
            .filter(|member| new.has(&new.name(member.name)))
        {
            let member = std::slice::from_ref(member);
            image.extend(write_members(member, &mut options, Some(new), losses));
        }
    }
    if !image.is_empty() || new.is_some() {
        format.put("image", image);
    }
    let image = write_members(&CONFIG, &mut options, old, losses);
    if !image.is_empty() || old.is_some() {
        config.put("imageConfig", image);
    }
    if options != ImageGenerationOptions::default() {
        losses.add(Owner::Request, None, "image_generation");
    }
}

/// Width and height of a size such as `1536x1024`.
fn dimensions(size: &str) -> Option<(u32, u32)> {
    let (width, height) = size.split_once('x')?;
    let edge = |text: &str| text.trim().parse::<u32>().ok().filter(|edge| *edge > 0);
    edge(width).zip(edge(height))
}

/// The closest ratio that the model accepts.
fn fit_ratio((width, height): (u32, u32), caps: &ResolvedModelCapabilities) -> String {
    let accepted = match caps.extended_image_ratios {
        true => &RATIOS[..],
        false => &RATIOS[..COMMON_RATIOS],
    };
    let log = |width: u32, height: u32| (f64::from(width) / f64::from(height)).ln();
    let distance = |ratio: &(u32, u32, &str)| (log(ratio.0, ratio.1) - log(width, height)).abs();
    let mut best = accepted[0];
    for ratio in accepted {
        if distance(ratio) < distance(&best) {
            best = *ratio;
        }
    }
    format!("{}:{}", best.0, best.1)
}

/// The smallest size that the model accepts and that covers the longest edge, or else the largest.
fn fit_size((width, height): (u32, u32), caps: &ResolvedModelCapabilities) -> Option<String> {
    let edge = width.max(height);
    let mut accepted = EDGES
        .iter()
        .filter(|(name, _)| caps.image_sizes.iter().any(|size| size == name));
    let largest = accepted.clone().next_back();
    let covering = accepted.find(|(_, limit)| edge <= *limit);
    covering.or(largest).map(|(name, _)| (*name).to_owned())
}
