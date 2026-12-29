//! Image requests of clients that ask for images in another way than the upstream expects.

use super::request::{Refused, Route};
use crate::urp::{
    BuiltinTool, Kind, Media, Medium, Modality, Node, Protocol, Request, Role, Shared, Tool,
    ToolSpec,
};

/// Refuses options that Gemini and Chat have no member for, where leaving them out would change
/// what kind of image the client gets, or how many.
pub(super) fn check_options(request: &Request, target: Protocol) -> Result<(), Refused> {
    let options = match (&request.image_generation, target) {
        (Some(options), Protocol::Gemini | Protocol::ChatCompletion) => options,
        _ => return Ok(()),
    };
    let gemini = target == Protocol::Gemini;
    let target = target.as_str();
    if options.n.is_some_and(|count| count > 1) {
        return Err(Refused::incapable(
            "unsupported_image_count",
            format!("{target} upstreams make one image per request"),
        ));
    }
    match options.output_format.as_deref() {
        Some(format) if matches!(format, "gif" | "svg") || (gemini && format == "webp") => {
            Err(Refused::incapable(
                "unsupported_image_format",
                format!("{target} upstreams cannot make {format} images"),
            ))
        }
        _ => Ok(()),
    }
}

pub(super) fn prepare(request: &mut Request, route: &Route<'_>) -> Result<(), Refused> {
    let target = route.target.protocol;
    let client = request.native.as_ref().map(|native| native.origin());
    let from_gemini = client == Some(Protocol::Gemini) && target != Protocol::Gemini;
    if from_gemini && wants_image(request, route) {
        request.image_generation = Some(Default::default());
        request.output_modalities = vec![Modality::Text, Modality::Image];
    }
    let task = request
        .image_generation
        .as_ref()
        .and_then(|options| options.task.as_deref())
        .filter(|task| *task != "TASK_UNSPECIFIED");
    if let Some(task) = task.filter(|_| target != Protocol::Gemini) {
        return Err(Refused::incapable(
            "unsupported_image_task",
            format!("image task {task} requires a Gemini upstream"),
        ));
    }
    let takes_one_prompt = matches!(
        target,
        Protocol::OpenaiImage | Protocol::OpenrouterImage | Protocol::Replicate
    );
    if from_gemini && takes_one_prompt {
        keep_last_edit(&mut request.input.nodes);
    }
    if target == Protocol::Responses
        && request.image_generation.is_some()
        && names_model(request, route)
    {
        name_model(&mut request.tools, route.logical_model);
    }
    Ok(())
}

/// A Gemini image model draws without being asked for an image.
fn wants_image(request: &Request, route: &Route<'_>) -> bool {
    let is_drawn = |node: &Node| {
        matches!(&node.kind, Kind::Media(media)
            if media.medium == Medium::Image && media.generated.is_some())
    };
    let draws = || {
        let model = route.logical_model;
        let resolved = route
            .catalog
            .resolve(Some(Protocol::Gemini), None, model, None);
        resolved.capabilities.image_output
    };
    request.image_generation.is_none()
        && request.output_modalities.is_empty()
        && (request.input.iter().any(is_drawn) || draws())
}

/// Leaves the images of the last answer with an image, and what the user said since. An image
/// endpoint takes some pictures and one prompt.
fn keep_last_edit(nodes: &mut Vec<Shared<Node>>) {
    let answer = |node: &Node| match &node.kind {
        Kind::Media(media) if node.role == Role::Assistant => is_picture(media),
        _ => false,
    };
    let Some(last) = nodes.iter().rposition(|node| answer(node)) else {
        return;
    };
    let before = nodes[..last]
        .iter()
        .rposition(|node| node.role == Role::User);
    let start = before.map_or(0, |at| at + 1);
    let mut kept = Vec::new();
    for (index, mut node) in std::mem::take(nodes).into_iter().enumerate().skip(start) {
        if answer(&node) {
            node.role = Role::User;
            // The client now hands the picture in.
            if let Kind::Media(media) = &mut node.kind {
                media.generated = None;
            }
            node.msg = None;
            kept.push(node);
        } else if index > last && node.role == Role::User {
            kept.push(node);
        }
    }
    *nodes = kept;
}

fn is_picture(media: &Media) -> bool {
    media.medium == Medium::Image && !media.thought
}

/// Whether the model of the request is an image model, which then belongs into the tool.
fn names_model(request: &Request, route: &Route<'_>) -> bool {
    if route.logical_model == request.model {
        return route.capabilities.responses_image_tool_model_passthrough;
    }
    let model = route.logical_model;
    let resolved = route
        .catalog
        .resolve(Some(Protocol::Responses), None, model, None);
    resolved.capabilities.responses_image_tool_model_passthrough
}

fn name_model(tools: &mut Vec<Tool>, name: &str) {
    let mut models = tools.iter_mut().filter_map(|tool| match &mut tool.spec {
        ToolSpec::Builtin {
            tool: BuiltinTool::ImageGeneration,
            origin: Protocol::Responses,
            model,
            ..
        } => Some(model),
        _ => None,
    });
    if let Some(first) = models.next() {
        for model in std::iter::once(first).chain(models) {
            model.get_or_insert_with(|| name.to_owned());
        }
        return;
    }
    tools.push(Tool {
        name: None,
        description: None,
        spec: ToolSpec::Builtin {
            tool: BuiltinTool::ImageGeneration,
            origin: Protocol::Responses,
            server: None,
            model: Some(name.to_owned()),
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
    });
}
