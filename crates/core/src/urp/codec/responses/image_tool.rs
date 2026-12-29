//! Turns a request for an image into the image generation tool, because the protocol has no other
//! way to ask for one.

use super::{ORIGIN, unsupported};
use crate::urp::{
    BuiltinTool, ImageGenerationOptions, Kind, Losses, Media, MediaUse, Medium, Modality, Node,
    Owner, Request, Role, Shared, Tool, ToolChoice, ToolRef, ToolSpec, Unsupported,
};
use serde_json::Value;

pub(super) fn prepare(request: &mut Request, losses: &mut Losses) -> Result<(), Unsupported> {
    let options = request.image_generation.take();
    let mask = take_mask(request)?;
    if mask.is_some() {
        put_base_first(&mut request.input.nodes);
    }
    let wanted = request.output_modalities.contains(&Modality::Image);
    if options.is_none() && mask.is_none() && !wanted {
        return Ok(());
    }
    if !request.tools.iter().any(is_image_tool) {
        request.tools.push(image_tool());
    }
    if request.output_modalities == [Modality::Image] && request.tool_choice.is_none() {
        request.tool_choice = Some(ToolChoice::Tool {
            tool: ToolRef::Builtin {
                tool: BuiltinTool::ImageGeneration,
                server: None,
                name: None,
            },
        });
    }
    let options = options.map(|options| fit(options, losses)).transpose()?;
    for tool in &mut request.tools {
        if let ToolSpec::Builtin {
            tool: BuiltinTool::ImageGeneration,
            origin: ORIGIN,
            image,
            mask: area,
            ..
        } = &mut tool.spec
        {
            if let Some(options) = &options {
                merge(image.get_or_insert_default(), options);
            }
            if area.is_none() {
                area.clone_from(&mask);
            }
        }
    }
    Ok(())
}

fn is_image_tool(tool: &Tool) -> bool {
    matches!(
        &tool.spec,
        ToolSpec::Builtin {
            tool: BuiltinTool::ImageGeneration,
            origin: ORIGIN,
            ..
        }
    )
}

fn image_tool() -> Tool {
    Tool {
        name: None,
        description: None,
        spec: ToolSpec::Builtin {
            tool: BuiltinTool::ImageGeneration,
            origin: ORIGIN,
            server: None,
            model: None,
            search: None,
            image: None,
            mask: None,
            client_search: None,
        },
        callers: Vec::new(),
        deferred: None,
        detached: None,
        cache: None,
        group: None,
        native: None,
    }
}

/// The tool edits the first image of the client, so the one that the mask is for goes there.
fn put_base_first(nodes: &mut [Shared<Node>]) {
    let is = |node: &Node, wanted: Option<MediaUse>| match &node.kind {
        Kind::Media(media) => {
            node.role == Role::User
                && media.medium == Medium::Image
                && wanted.is_none_or(|purpose| media.purpose == purpose)
        }
        _ => false,
    };
    let base = nodes
        .iter()
        .position(|node| is(node, Some(MediaUse::EditBase)));
    let first = nodes.iter().position(|node| is(node, None));
    if let (Some(first), Some(base)) = (first, base) {
        nodes[first..=base].rotate_right(1);
    }
}

/// The tool takes the mask as an option, not as a part of the conversation.
fn take_mask(request: &mut Request) -> Result<Option<Box<Media>>, Unsupported> {
    let mut masks = Vec::new();
    for node in request.input.iter() {
        let Kind::Media(media) = &node.kind else {
            continue;
        };
        match media.purpose {
            MediaUse::EditMask => masks.push(media.clone()),
            MediaUse::EditMaskWhite => {
                return Err(unsupported("an image mask without transparency"));
            }
            MediaUse::EditMarkup => return Err(unsupported("an image markup")),
            _ => {}
        }
    }
    if masks.len() > 1 {
        return Err(unsupported("several image masks"));
    }
    if !masks.is_empty() {
        let is_mask = |node: &Node| matches!(&node.kind, Kind::Media(media) if media.purpose == MediaUse::EditMask);
        request.input.nodes.retain(|node| !is_mask(node));
    }
    Ok(masks.pop())
}

/// Removes the options that the tool does not have.
fn fit(
    mut options: ImageGenerationOptions,
    losses: &mut Losses,
) -> Result<ImageGenerationOptions, Unsupported> {
    if options.n.take().is_some_and(|count| count > 1) {
        return Err(unsupported("several images"));
    }
    // The tool always returns the bytes.
    options.response_format = None;
    if options.style.take().is_some() {
        losses.add(Owner::Request, None, "image_generation.style");
    }
    Ok(options)
}

fn merge(held: &mut ImageGenerationOptions, more: &ImageGenerationOptions) {
    let mut fields = held.to_object();
    fields.extend(more.to_object());
    if let Ok(merged) = serde_json::from_value(Value::Object(fields)) {
        *held = merged;
    }
}
