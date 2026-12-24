//! What the image endpoints refuse on their own, whatever the provider is.

use super::*;
use crate::media::bytes::essence;
use crate::urp::{ImageGenerationOptions, Kind, Media, MediaUse, Request, Source};

const MAX_PROMPT_CHARS: usize = 32_000;
const MAX_IMAGES: usize = 16;

pub(super) fn invalid(message: impl Into<String>) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
}

pub(super) fn check(request: &Request, operation: Operation) -> AppResult<()> {
    let unknown = request.native.as_ref().map(|native| native.unknown());
    let unknown = unknown.unwrap_or_default();
    for (path, _) in &unknown {
        check_unread(path)?;
    }
    check_prompt(request)?;
    let too_long = |id: &String| id.chars().count() > 128;
    if request.safety_identifier.as_ref().is_some_and(too_long) {
        return Err(unread("safety_identifier"));
    }
    let options = request.image_generation.as_ref();
    if options
        .and_then(|options| options.n)
        .is_some_and(|n| !(1..=10).contains(&n))
    {
        return Err(unread("n"));
    }
    let is_edit = operation == Operation::Edit;
    let rewrites = unknown
        .iter()
        .any(|(path, _)| path.split('.').next() == Some("prompt_rewriter"));
    if let Some(options) = options {
        options
            .validate_image_request(is_edit, request.stream == Some(true), rewrites)
            .map_err(invalid)?;
    }
    if is_edit {
        check_pictures(request, rewrites)?;
    }
    Ok(())
}

/// The codec leaves a member in the layout that it cannot read. Of those that it knows, that is a
/// mistake of the client.
fn check_unread(path: &str) -> AppResult<()> {
    let name = path.split('.').next().unwrap_or(path);
    let is_known = matches!(name, "prompt" | "stream" | "user" | "safety_identifier")
        || ImageGenerationOptions::KEYS.contains(&name);
    // A member below a known one is new to us and belongs to the provider.
    if is_known && name == path {
        return Err(unread(name));
    }
    Ok(())
}

fn unread(name: &str) -> AppError {
    let message = match name {
        "prompt" => "missing or empty prompt".to_owned(),
        "n" => "n must be an integer from 1 through 10".to_owned(),
        "stream" => "stream must be a boolean or null".to_owned(),
        "user" => "user must be a string or null".to_owned(),
        "safety_identifier" => {
            "safety_identifier must be a string of at most 128 characters".to_owned()
        }
        name => format!("invalid {name}"),
    };
    invalid(message).with_param(name)
}

fn check_prompt(request: &Request) -> AppResult<()> {
    let prompt = request
        .input
        .nodes
        .iter()
        .find_map(|node| match &node.kind {
            Kind::Text(text) => Some(text.text.as_str()),
            _ => None,
        });
    let prompt = prompt.filter(|text| !text.trim().is_empty());
    let prompt = prompt.ok_or_else(|| unread("prompt"))?;
    // A long text can be a reference to the disk. No character takes more than four bytes.
    if crate::payload::text_len(prompt) > 4 * MAX_PROMPT_CHARS
        || prompt.chars().count() > MAX_PROMPT_CHARS
    {
        let message = format!("prompt must contain at most {MAX_PROMPT_CHARS} characters");
        return Err(invalid(message).with_param("prompt"));
    }
    Ok(())
}

fn check_pictures(request: &Request, rewrites_prompt: bool) -> AppResult<()> {
    let (mut images, mut masks, mut markups) = (0, 0, Vec::new());
    for node in &request.input.nodes {
        match &node.kind {
            Kind::Media(media) => match media.purpose {
                MediaUse::EditMask | MediaUse::EditMaskWhite => masks += 1,
                MediaUse::EditMarkup => markups.push(&**media),
                MediaUse::Content | MediaUse::Markdown | MediaUse::EditBase => images += 1,
            },
            Kind::Opaque(_) => {
                return Err(invalid(
                    "each image reference requires exactly one non-empty image_url or file_id",
                ));
            }
            _ => {}
        }
    }
    if !(1..=MAX_IMAGES).contains(&images) {
        return Err(invalid(format!(
            "image edits require 1 through {MAX_IMAGES} source images"
        )));
    }
    if masks > 1 {
        return Err(invalid("image edits accept at most one mask"));
    }
    let Some(markup) = markups.first() else {
        return Ok(());
    };
    if markups.len() > 1 {
        return Err(invalid("image edits accept at most one markup"));
    }
    if masks > 0 || rewrites_prompt {
        let message = "markup cannot be combined with mask or prompt_rewriter";
        return Err(invalid(message).with_param("markup"));
    }
    check_markup(markup).map_err(|message| invalid(message).with_param("markup"))
}

fn check_markup(markup: &Media) -> Result<(), &'static str> {
    match &markup.source {
        Source::Url { url } if !url.starts_with("https://") => Err("markup URL must use HTTPS"),
        Source::Inline { .. }
            if markup.media_type.as_deref().map(essence).as_deref() != Some("image/png") =>
        {
            Err("markup must be PNG")
        }
        _ => Ok(()),
    }
}
