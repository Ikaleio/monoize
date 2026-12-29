//! The options of an image request, under the names that OpenAI gave them.

use super::ask::lose;
use crate::urp::{
    ImageGenerationOptions, Losses, Reader,
    codec::value::{Object, filled, is_filled},
    image_generation::{SvgOptions, SvgReasoning},
};
use serde_json::Value;

type Field<T> = fn(&mut ImageGenerationOptions) -> &mut Option<T>;

const WORDS: [(&str, Field<String>); 11] = [
    ("size", |options| &mut options.size),
    ("aspect_ratio", |options| &mut options.aspect_ratio),
    ("resolution", |options| &mut options.resolution),
    ("quality", |options| &mut options.quality),
    ("complexity", |options| &mut options.complexity),
    ("style", |options| &mut options.style),
    ("background", |options| &mut options.background),
    ("moderation", |options| &mut options.moderation),
    ("input_fidelity", |options| &mut options.input_fidelity),
    ("output_format", |options| &mut options.output_format),
    ("response_format", |options| &mut options.response_format),
];

const COUNTS: [(&str, Field<u32>); 3] = [
    ("n", |options| &mut options.n),
    ("frame_count", |options| &mut options.frame_count),
    ("frame_duration_ms", |options| {
        &mut options.frame_duration_ms
    }),
];

const SMALL_COUNTS: [(&str, Field<u8>); 2] = [
    ("output_compression", |options| {
        &mut options.output_compression
    }),
    ("partial_images", |options| &mut options.partial_images),
];

/// Whether the member holds words, also when they look like a number.
pub(super) fn is_text(name: &str) -> bool {
    WORDS.iter().any(|(known, _)| *known == name)
}

pub(super) fn read(reader: &mut Reader) -> ImageGenerationOptions {
    fn small<T: TryFrom<u64>>(value: Value) -> Result<T, Value> {
        let number = value.as_u64().and_then(|number| T::try_from(number).ok());
        number.ok_or(value)
    }
    let mut options = ImageGenerationOptions::default();
    for (name, field) in WORDS {
        *field(&mut options) = reader.take(name, filled);
    }
    for (name, field) in COUNTS {
        *field(&mut options) = reader.take(name, small);
    }
    for (name, field) in SMALL_COUNTS {
        *field(&mut options) = reader.take(name, small);
    }
    if reader
        .peek("svg")
        .is_some_and(|svg| is_filled(svg.get("model")))
    {
        options.svg = reader.object("svg", |svg| SvgOptions {
            model: svg.take("model", filled).unwrap_or_default(),
            reasoning: svg.object("reasoning", |reasoning| SvgReasoning {
                effort: reasoning.take("effort", filled),
            }),
        });
    }
    options
}

/// Writes the options that the target accepts, and lists the others.
pub(super) fn write(
    options: &ImageGenerationOptions,
    accepted: &[&str],
    object: &mut Object,
    losses: &mut Losses,
) {
    for (name, value) in options.to_object() {
        if accepted.contains(&name.as_str()) {
            object.insert(name, value);
        } else {
            lose(losses, &[(true, &format!("image_generation.{name}"))]);
        }
    }
}
