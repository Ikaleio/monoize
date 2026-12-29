//! Finds media wherever a request or a response can hold some.

use crate::urp::{
    ConfigUpdate, Delta, EventKind, Generated, Kind, Media, MediaUse, Medium, Native, Node,
    Request, Role, Source, StreamEvent, Tool, ToolChange, ToolEntry, ToolSpec, Transcript,
};

/// Media at one place. A document that consists of blocks is not one, its blocks are.
pub struct Spot<'a> {
    pub(super) role: &'a Role,
    pub(super) medium: Medium,
    pub(super) purpose: MediaUse,
    pub(super) source: &'a mut Source,
    pub(super) media_type: &'a mut Option<String>,
    generated: Option<&'a mut Generated>,
    native: Option<&'a mut Native>,
}

/// Unknown members with these names describe the bytes next to them.
const FACTS: [&str; 6] = [
    "media_type",
    "mime_type",
    "mimeType",
    "output_format",
    "width",
    "height",
];

impl Spot<'_> {
    pub(super) fn is_mask(&self) -> bool {
        matches!(
            self.purpose,
            MediaUse::EditMask | MediaUse::EditMaskWhite | MediaUse::EditMarkup
        )
    }

    /// Puts other bytes in the place of the old ones, and changes what described those. The
    /// signature of the node stays, because Gemini refuses its own image without one.
    pub(super) fn replace(&mut self, media_type: Option<String>, data: String) {
        *self.source = Source::Inline { data };
        if media_type.is_some() {
            *self.media_type = media_type;
        }
        if let Some(format) = self
            .generated
            .as_mut()
            .and_then(|generated| generated.output_format.as_mut())
            && let Some(name) = self.media_type.as_deref().and_then(output_format)
        {
            name.clone_into(format);
        }
        if let Some(native) = &mut self.native {
            forget_bytes(native);
        }
    }
}

/// Removes the unknown members that describe bytes which are gone.
fn forget_bytes(native: &mut Native) {
    native.retain_unknown(|path, _| {
        let name = path.rsplit('.').next().unwrap_or(path);
        !FACTS.contains(&name)
    });
}

/// Like [`forget_bytes`], for the object around an image, which also repeats parts of the request.
pub(super) fn forget_bytes_at_top(native: &mut Native) {
    for name in FACTS {
        native.remove_unknown(name);
    }
}

/// The name that OpenAI gives an image type.
fn output_format(media_type: &str) -> Option<&str> {
    match media_type {
        "image/svg+xml" => Some("svg"),
        other => other.strip_prefix("image/"),
    }
}

/// A request, a conversation, or the events of a stream.
pub trait Holder {
    fn spots(&mut self) -> Vec<Spot<'_>> {
        self.spots_with(|_| true)
    }

    /// At least the places of the media that `wanted` accepts. A node without any can go on being
    /// shared with the other turns of its conversation.
    fn spots_with(&mut self, wanted: fn(&Media) -> bool) -> Vec<Spot<'_>>;
}

impl Holder for Transcript {
    fn spots_with(&mut self, wanted: fn(&Media) -> bool) -> Vec<Spot<'_>> {
        let mut found = Vec::new();
        let has_wanted = |node: &Node| media_of(&[], [node]).into_iter().any(wanted);
        for node in self.nodes.iter_mut().filter(|node| has_wanted(node)) {
            in_node(node, &mut found);
        }
        found
    }
}

impl Holder for Request {
    fn spots_with(&mut self, wanted: fn(&Media) -> bool) -> Vec<Spot<'_>> {
        let mut found = Vec::new();
        in_tools(&mut self.tools, &mut found);
        found.append(&mut self.input.spots_with(wanted));
        found
    }
}

impl Holder for [StreamEvent] {
    fn spots_with(&mut self, _: fn(&Media) -> bool) -> Vec<Spot<'_>> {
        let mut found = Vec::new();
        for event in self {
            match &mut event.kind {
                EventKind::NodeStart { node, .. } | EventKind::NodeDone { node, .. } => {
                    in_node(node, &mut found);
                }
                EventKind::NodeDelta {
                    delta:
                        Delta::Preview {
                            source, media_type, ..
                        },
                    ..
                } => found.push(Spot {
                    role: &Role::Assistant,
                    medium: Medium::Image,
                    purpose: MediaUse::Content,
                    source,
                    media_type,
                    generated: None,
                    native: None,
                }),
                EventKind::Done { output, .. } => {
                    for entry in output {
                        in_node(&mut entry.node, &mut found);
                    }
                }
                _ => {}
            }
        }
        found
    }
}

fn in_nodes<'a>(nodes: &'a mut [Node], found: &mut Vec<Spot<'a>>) {
    for node in nodes {
        in_node(node, found);
    }
}

fn in_node<'a>(node: &'a mut Node, found: &mut Vec<Spot<'a>>) {
    let Node {
        role, kind, native, ..
    } = node;
    match kind {
        Kind::Media(media) => in_media(media, role, native.as_mut(), found),
        Kind::ToolResult(result) => in_nodes(&mut result.output, found),
        Kind::ConfigUpdate(update) => {
            let ConfigUpdate { tools, .. } = &mut **update;
            in_changes(tools.as_mut_slice(), found);
        }
        Kind::Compaction(compaction) => in_changes(&mut compaction.tool_changes, found),
        _ => {}
    }
}

fn in_media<'a>(
    media: &'a mut Media,
    role: &'a Role,
    native: Option<&'a mut Native>,
    found: &mut Vec<Spot<'a>>,
) {
    match &mut media.source {
        Source::Blocks { blocks } => in_nodes(blocks, found),
        source => found.push(Spot {
            role,
            medium: media.medium,
            purpose: media.purpose,
            source,
            media_type: &mut media.media_type,
            generated: media.generated.as_mut(),
            native,
        }),
    }
}

fn in_changes<'a>(changes: &'a mut [ToolChange], found: &mut Vec<Spot<'a>>) {
    for change in changes {
        let (ToolChange::Replace { tools: entries } | ToolChange::Edit { add: entries, .. }) =
            change;
        for entry in entries {
            if let ToolEntry::Define(tool) = entry {
                in_tools(std::slice::from_mut(&mut **tool), found);
            }
        }
    }
}

/// An image tool can hold the mask of an image in the conversation.
fn in_tools<'a>(tools: &'a mut [Tool], found: &mut Vec<Spot<'a>>) {
    for tool in tools {
        match &mut tool.spec {
            ToolSpec::Builtin {
                mask: Some(mask), ..
            } => in_media(mask, &Role::User, None, found),
            ToolSpec::Namespace { tools } => in_tools(tools, found),
            _ => {}
        }
    }
}

/// The same places, for reading.
pub(super) fn media_of<'a>(
    tools: &'a [Tool],
    nodes: impl IntoIterator<Item = &'a Node>,
) -> Vec<&'a Media> {
    let mut found = Vec::new();
    look_in_tools(tools, &mut found);
    look_in_nodes(nodes, &mut found);
    found
}

fn look_in_nodes<'a>(nodes: impl IntoIterator<Item = &'a Node>, found: &mut Vec<&'a Media>) {
    for node in nodes {
        match &node.kind {
            Kind::Media(media) => match &media.source {
                Source::Blocks { blocks } => look_in_nodes(blocks, found),
                _ => found.push(media),
            },
            Kind::ToolResult(result) => look_in_nodes(&result.output, found),
            Kind::ConfigUpdate(update) => look_in_changes(update.tools.as_slice(), found),
            Kind::Compaction(compaction) => look_in_changes(&compaction.tool_changes, found),
            _ => {}
        }
    }
}

fn look_in_changes<'a>(changes: &'a [ToolChange], found: &mut Vec<&'a Media>) {
    for change in changes {
        let (ToolChange::Replace { tools: entries } | ToolChange::Edit { add: entries, .. }) =
            change;
        for entry in entries {
            if let ToolEntry::Define(tool) = entry {
                look_in_tools(std::slice::from_ref(tool), found);
            }
        }
    }
}

fn look_in_tools<'a>(tools: &'a [Tool], found: &mut Vec<&'a Media>) {
    for tool in tools {
        match &tool.spec {
            ToolSpec::Builtin {
                mask: Some(mask), ..
            } => found.push(mask),
            ToolSpec::Namespace { tools } => look_in_tools(tools, found),
            _ => {}
        }
    }
}
