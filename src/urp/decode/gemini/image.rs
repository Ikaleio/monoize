use crate::urp::{GEMINI_IMAGE_FORMAT_KEY, ImageGenerationOptions};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

pub(crate) const RATIOS: &[(&str, &str)] = &[
    ("1:1", "ONE_BY_ONE"),
    ("2:3", "TWO_BY_THREE"),
    ("3:2", "THREE_BY_TWO"),
    ("3:4", "THREE_BY_FOUR"),
    ("4:3", "FOUR_BY_THREE"),
    ("4:5", "FOUR_BY_FIVE"),
    ("5:4", "FIVE_BY_FOUR"),
    ("9:16", "NINE_BY_SIXTEEN"),
    ("16:9", "SIXTEEN_BY_NINE"),
    ("21:9", "TWENTY_ONE_BY_NINE"),
    ("1:4", "ONE_BY_FOUR"),
    ("4:1", "FOUR_BY_ONE"),
    ("1:8", "ONE_BY_EIGHT"),
    ("8:1", "EIGHT_BY_ONE"),
];
pub(crate) const SIZES: &[(&str, &str)] = &[
    ("512", "FIVE_TWELVE"),
    ("1K", "ONE_K"),
    ("2K", "TWO_K"),
    ("4K", "FOUR_K"),
    ("8K", "EIGHT_K"),
];

fn decode_enum(value: String, prefix: &str, entries: &[(&str, &str)]) -> String {
    entries
        .iter()
        .find(|(_, name)| value.strip_prefix(prefix) == Some(*name))
        .map_or(value, |(native, _)| native.to_string())
}

fn take_string(object: &mut Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match object.remove(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        _ => Err(format!("Gemini image field {key} must be a string")),
    }
}

pub(super) fn decode_image_config(
    extra: &mut HashMap<String, Value>,
    image_requested: bool,
) -> Result<Option<ImageGenerationOptions>, String> {
    let Some(config) = extra
        .get_mut("generationConfig")
        .and_then(Value::as_object_mut)
    else {
        return Ok(None);
    };
    let mut image = ImageGenerationOptions::default();
    let has_legacy = config.contains_key("imageConfig");
    if let Some(native) = config.get_mut("imageConfig") {
        let native = native
            .as_object_mut()
            .ok_or("imageConfig must be an object")?;
        image.aspect_ratio = take_string(native, "aspectRatio")?;
        image.resolution = take_string(native, "imageSize")?;
        image.task = take_string(native, "task")?;
        image.background = take_string(native, "background")?.map(|s| s.to_ascii_lowercase());
    }
    let modern = config
        .get_mut("responseFormat")
        .and_then(|f| f.get_mut("image"));
    if !image_requested && !has_legacy && modern.is_none() {
        return Ok(None);
    }
    // Only field placement belongs to extras. Values always come from the typed options.
    let mut fields = Vec::new();
    if let Some(modern) = modern {
        let modern = modern
            .as_object_mut()
            .ok_or("responseFormat.image must be an object")?;
        for (key, target, prefix, entries) in [
            (
                "aspectRatio",
                &mut image.aspect_ratio,
                "ASPECT_RATIO_",
                RATIOS,
            ),
            ("imageSize", &mut image.resolution, "IMAGE_SIZE_", SIZES),
        ] {
            if let Some(value) = take_string(modern, key)? {
                if target.is_some() {
                    return Err(format!(
                        "Specify {key} in only one Gemini image configuration"
                    ));
                }
                fields.push(key);
                *target = Some(decode_enum(value, prefix, entries));
            }
        }
        image.output_format = take_string(modern, "mimeType")?.map(|v| match v.as_str() {
            "IMAGE_JPEG" => "jpeg".into(),
            "IMAGE_PNG" => "png".into(),
            _ => v,
        });
        image.response_format = take_string(modern, "delivery")?.map(|v| match v.as_str() {
            "URI" => "url".into(),
            "INLINE" => "b64_json".into(),
            _ => v,
        });
    }
    if config
        .get("imageConfig")
        .and_then(Value::as_object)
        .is_some_and(Map::is_empty)
    {
        config.remove("imageConfig");
        fields.push("imageConfig");
    }
    if let Some(format) = config
        .get_mut("responseFormat")
        .and_then(Value::as_object_mut)
        && format
            .get("image")
            .and_then(Value::as_object)
            .is_some_and(Map::is_empty)
    {
        format.remove("image");
        fields.push("image");
        if format.is_empty() {
            config.remove("responseFormat");
        }
    }
    extra.insert(GEMINI_IMAGE_FORMAT_KEY.into(), json!(fields));
    Ok(Some(image))
}
