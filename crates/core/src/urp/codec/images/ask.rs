//! What an image model gets of a request.

use crate::urp::{
    BuiltinTool, Compact, ImageGenerationOptions, Kind, Layout, Losses, Media, MediaUse, Medium,
    Modality, Node, Owner, Protocol, Refusal, Request, ResponseFormat, Role, Shared, Source, Text,
    Tool, ToolChoice, ToolRef, ToolSpec, Transcript, Unsupported, codec::adapt,
};
use serde_json::{Map, Number, Value};

/// The members of a request that at least one image protocol can write.
#[derive(Debug)]
pub(super) struct Ask {
    pub model: String,
    /// See [`current`].
    pub nodes: Vec<Node>,
    pub options: ImageGenerationOptions,
    pub stream: Option<bool>,
    pub seed: Option<i64>,
    pub max_output_tokens: Option<u64>,
    pub temperature: Option<Number>,
    pub top_p: Option<Number>,
    pub session: Option<String>,
    pub user: Option<String>,
    pub safety_identifier: Option<String>,
    pub extra: Map<String, Value>,
    /// Present when a client of the target protocol sent the request.
    pub layout: Option<Layout>,
}

pub(super) fn unsupported(target: Protocol, what: &'static str) -> Unsupported {
    Unsupported { target, what }
}

/// Lists the members that are present.
pub(super) fn lose(losses: &mut Losses, members: &[(bool, &str)]) {
    for (_, name) in members.iter().filter(|(present, _)| *present) {
        losses.add(Owner::Request, None, *name);
    }
}

impl Ask {
    pub fn of(
        mut request: Request,
        target: Protocol,
        losses: &mut Losses,
    ) -> Result<Self, Unsupported> {
        adapt::translate_markers(&mut request, None, losses);
        if let Some(what) = request.history.reference() {
            return Err(unsupported(target, what));
        }
        let Request {
            model,
            fallback,
            input,
            history,
            stream,
            // The answer always reports it.
            stream_usage: _,
            candidates,
            max_output_tokens,
            temperature,
            top_p,
            top_k,
            seed,
            presence_penalty,
            frequency_penalty,
            stop,
            logprobs,
            reasoning,
            verbosity,
            response_format,
            output_modalities,
            image_generation,
            audio,
            tools,
            tool_choice,
            parallel_tool_calls,
            cache,
            service,
            compaction,
            context_edits,
            background,
            moderation,
            session,
            user,
            safety_identifier,
            metadata,
            extra,
            native,
        } = request;
        if candidates.is_some_and(|count| count > 1) {
            return Err(unsupported(target, "several choices"));
        }
        if matches!(compaction, Some(Compact::Now { .. } | Compact::Window)) {
            return Err(unsupported(target, "a request for a summary"));
        }
        let speaks = |kind: &Modality| !matches!(kind, Modality::Image | Modality::Text);
        let structured = |format: &ResponseFormat| *format != ResponseFormat::Text;
        lose(
            losses,
            &[
                (fallback.is_some(), "fallback"),
                (history.store == Some(true), "history.store"),
                (top_k.is_some(), "top_k"),
                (presence_penalty.is_some(), "presence_penalty"),
                (frequency_penalty.is_some(), "frequency_penalty"),
                (!stop.is_empty(), "stop"),
                (logprobs.is_some(), "logprobs"),
                (reasoning.is_some(), "reasoning"),
                (verbosity.is_some(), "verbosity"),
                (
                    response_format.as_ref().is_some_and(structured),
                    "response_format",
                ),
                (output_modalities.iter().any(speaks), "output_modalities"),
                (audio.is_some(), "audio"),
                (tool_choice.as_ref().is_some_and(calls), "tool_choice"),
                (parallel_tool_calls.is_some(), "parallel_tool_calls"),
                (cache.key.is_some() || cache.retention.is_some(), "cache"),
                (service.tier.is_some(), "service.tier"),
                (service.speed.is_some(), "service.speed"),
                (service.region.is_some(), "service.region"),
                (compaction.is_some(), "compaction"),
                (!context_edits.is_empty(), "context_edits"),
                (background == Some(true), "background"),
                (moderation.is_some(), "moderation"),
                (!metadata.is_empty(), "metadata"),
            ],
        );
        let nodes = input.nodes.into_iter().map(Shared::into_inner);
        let mut nodes = current(nodes.collect(), losses);
        let tool = image_tool(tools, &model, &mut nodes, losses);
        let options = image_generation.or(tool).unwrap_or_default();
        let task = options.task.as_deref();
        if task.is_some_and(|task| task != "TASK_UNSPECIFIED") {
            return Err(unsupported(target, "an image task such as upscaling"));
        }
        Ok(Self {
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
            layout: native.and_then(|native| native.into_layout(target)),
        })
    }
}

/// Whether a choice asks for anything but an image.
fn calls(choice: &ToolChoice) -> bool {
    !matches!(
        choice,
        ToolChoice::Auto
            | ToolChoice::Tool {
                tool: ToolRef::Builtin {
                    tool: BuiltinTool::ImageGeneration,
                    ..
                }
            }
    )
}

/// Takes the options of an image tool, because the target does what the tool does. Its mask joins
/// the pictures.
fn image_tool(
    tools: Vec<Tool>,
    model: &str,
    nodes: &mut Vec<Node>,
    losses: &mut Losses,
) -> Option<ImageGenerationOptions> {
    let mut options = None;
    for tool in tools {
        match tool.spec {
            ToolSpec::Builtin {
                tool: BuiltinTool::ImageGeneration,
                model: named,
                image,
                mask,
                ..
            } if options.is_none() => {
                options = Some(image.map_or_else(Default::default, |image| *image));
                nodes.extend(mask.map(|mask| Node::new(Role::User, Kind::Media(mask))));
                if named.is_some_and(|named| named != model) {
                    losses.add(Owner::Tool, None, "model");
                }
            }
            _ => losses.add(Owner::Request, None, "tools"),
        }
    }
    options
}

/// The nodes that matter for the next image. When the model already made images, the user goes on
/// with the last of them: these become pictures to edit, and only the user turns behind them count.
/// Without this rule the prompt would ask for the earlier image again.
fn current(nodes: Vec<Node>, losses: &mut Losses) -> Vec<Node> {
    let Some(turn) = LastPictures::of(nodes.iter()) else {
        return nodes;
    };
    let mut kept = Vec::new();
    for (index, mut node) in nodes.into_iter().enumerate() {
        if turn.holds(index, &node) {
            node.role = Role::User;
            kept.push(node);
        } else if turn.follows(index, &node) || matches!(node.role, Role::System | Role::Developer)
        {
            kept.push(node);
        } else {
            forget(&node, losses);
        }
    }
    kept
}

/// The nodes between which the model made its last images.
struct LastPictures {
    first: usize,
    last: usize,
}

impl LastPictures {
    fn is_made(node: &Node) -> bool {
        node.role == Role::Assistant
            && matches!(&node.kind, Kind::Media(media) if media.medium == Medium::Image && !media.thought)
    }

    fn of<'a>(
        nodes: impl DoubleEndedIterator<Item = &'a Node> + ExactSizeIterator + Clone,
    ) -> Option<Self> {
        let last = nodes.clone().rposition(Self::is_made)?;
        let first = nodes.take(last).rposition(|node| node.role == Role::User);
        Some(Self {
            first: first.map_or(0, |at| at + 1),
            last,
        })
    }

    fn holds(&self, index: usize, node: &Node) -> bool {
        index >= self.first && Self::is_made(node)
    }

    /// Whether the user said this after the images.
    fn follows(&self, index: usize, node: &Node) -> bool {
        index > self.last && node.role == Role::User
    }
}

/// How many images an image model gets to see. Masks and marks belong to one of them.
pub fn count_pictures(input: &Transcript) -> u64 {
    let turn = LastPictures::of(input.iter());
    let is_seen = |index: usize, node: &Node| match &turn {
        Some(turn) => turn.holds(index, node) || turn.follows(index, node),
        None => node.role == Role::User,
    };
    let is_picture = |node: &Node| {
        matches!(&node.kind, Kind::Media(media) if media.medium == Medium::Image
            && !matches!(media.purpose, MediaUse::EditMask | MediaUse::EditMaskWhite | MediaUse::EditMarkup))
    };
    let nodes = input.iter().enumerate();
    let seen = nodes.filter(|&(index, node)| is_picture(node) && is_seen(index, node));
    seen.count() as u64
}

/// Lists a node that the target does not see.
pub(super) fn forget(node: &Node, losses: &mut Losses) {
    if node.kind != Kind::Empty {
        losses.add(Owner::Node, None, node.role.as_str());
    }
}

/// Words and media, in their order.
#[derive(Debug, Default)]
pub(super) struct Turn {
    words: Vec<String>,
    /// Media nodes, and opaque nodes of the target protocol.
    pub media: Vec<Node>,
}

impl Turn {
    /// The user turns, for an endpoint that takes one prompt. Instructions and earlier answers have
    /// no place there.
    pub fn of_user(
        nodes: Vec<Node>,
        target: Protocol,
        losses: &mut Losses,
    ) -> Result<Self, Unsupported> {
        let mut turn = Self::default();
        for node in nodes {
            if node.role == Role::User {
                turn.add(node, target, losses)?;
            } else {
                forget(&node, losses);
            }
        }
        Ok(turn)
    }

    pub fn add(
        &mut self,
        mut node: Node,
        target: Protocol,
        losses: &mut Losses,
    ) -> Result<(), Unsupported> {
        if node.signature.take().is_some() {
            losses.add(Owner::Node, None, "signature");
        }
        match node.kind {
            Kind::Text(Text {
                text,
                // Only an answer has them.
                citations: _,
                logprobs: _,
            })
            | Kind::Refusal(Refusal { text, logprobs: _ }) => self.words.push(text),
            Kind::Media(media) => match *media {
                Media {
                    source: Source::Text { text },
                    title,
                    context,
                    ..
                } => self
                    .words
                    .extend(title.into_iter().chain(context).chain([text])),
                Media {
                    source: Source::Blocks { blocks },
                    title,
                    context,
                    ..
                } => {
                    self.words.extend(title.into_iter().chain(context));
                    for block in blocks {
                        self.add(block, target, losses)?;
                    }
                }
                media => self.media.push(Node {
                    kind: Kind::Media(Box::new(media)),
                    ..node
                }),
            },
            Kind::ToolResult(result) => {
                for part in result.output {
                    self.add(part, target, losses)?;
                }
            }
            Kind::Opaque(opaque) if opaque.origin == target => self.media.push(Node {
                kind: Kind::Opaque(opaque),
                ..node
            }),
            Kind::Opaque(opaque) if opaque.notice => {
                losses.add(Owner::Node, Some(opaque.origin), opaque.name);
            }
            Kind::Opaque(_) => return Err(unsupported(target, "a native part")),
            Kind::Reasoning(_) => losses.add(Owner::Node, None, "reasoning"),
            Kind::ConfigUpdate(_) => losses.add(Owner::Node, None, "config_update"),
            Kind::BuiltinCall(call) if call.tool == BuiltinTool::WebSearch => {
                losses.add(Owner::Node, None, "builtin_call");
            }
            Kind::BuiltinResult(result) if result.tool == BuiltinTool::WebSearch => {
                losses.add(Owner::Node, None, "builtin_result");
            }
            Kind::ToolCall(_) | Kind::BuiltinCall(_) | Kind::BuiltinResult(_) => {
                return Err(unsupported(target, "a tool call"));
            }
            Kind::Compaction(compaction) => match compaction.summary {
                Some(summary) => self.words.push(summary),
                None => return Err(unsupported(target, "an encrypted summary")),
            },
            Kind::Empty => {}
        }
        Ok(())
    }

    /// The words as one text.
    pub fn prompt(&mut self) -> Option<String> {
        let mut words = std::mem::take(&mut self.words);
        if words.len() > 1 {
            words.retain(|text| !text.trim().is_empty());
        }
        let mut words = words.into_iter();
        let mut prompt = words.next()?;
        for text in words {
            prompt.push('\n');
            prompt.push_str(&text);
        }
        Some(prompt)
    }
}

/// The name of a medium in an error.
pub(super) fn name_of(media: &Media) -> &'static str {
    match (media.purpose, media.medium) {
        (MediaUse::EditMask | MediaUse::EditMaskWhite, _) => "an image mask",
        (MediaUse::EditMarkup, _) => "an image markup",
        (_, Medium::Image) => "an image that only its provider can open",
        (_, Medium::Audio) => "a recording",
        (_, Medium::Video) => "a video",
        (_, Medium::Document) => "a document",
    }
}
