//! Content parts of a message or a tool output.

use super::{ORIGIN, citations, media, opaque, type_of, typed, unsupported, write_opaque};
use crate::urp::{
    Kind, Layout, Losses, Media, Medium, Node, OpaqueLevel, Owner, Reader, Refusal, Role, Source,
    Spelling, Text, Unsupported,
    codec::openai::{cache_breakpoint, logprobs, write_cache_breakpoint, write_logprobs},
    codec::value::{Object, Parsed, Put, filled, string, token},
};
use serde_json::Value;

const TEXTS: [&str; 3] = ["input_text", "output_text", "text"];

/// Reads a string or a list of parts. An empty one stays in the layout.
pub(super) fn read_all(value: Value, owner: &Role, nodes: &mut Vec<Node>) -> Parsed<Spelling> {
    let parts = match value {
        Value::Array(parts) if !parts.is_empty() => parts,
        Value::Object(part) => vec![Value::Object(part)],
        other => {
            nodes.push(Node::text(owner.clone(), filled(other)?));
            return Ok(Spelling::Plain);
        }
    };
    nodes.extend(parts.into_iter().map(|part| read(part, owner)));
    Ok(Spelling::List)
}

pub(super) fn read(value: Value, owner: &Role) -> Node {
    let object = match value {
        Value::Object(object) => object,
        Value::String(text) => return Node::text(owner.clone(), text),
        other => return opaque(owner.clone(), OpaqueLevel::Part, "", other),
    };
    let name = type_of(&object).to_owned();
    let mut reader = Reader::new(object);
    let Some(kind) = kind(&name, owner, &mut reader) else {
        let body = reader.into_object().map_or(Value::Null, Value::Object);
        return opaque(owner.clone(), OpaqueLevel::Part, &name, body);
    };
    let _ = reader.take_spelled("type", token);
    let id = match kind {
        Kind::Media(_) => reader.take("id", filled),
        _ => None,
    };
    let cache = cache_breakpoint(&mut reader);
    let mut node = Node::new(owner.clone(), kind).with_native(ORIGIN, reader.finish());
    node.id = id;
    node.cache = cache;
    node
}

/// `None` leaves the reader untouched.
fn kind(name: &str, owner: &Role, reader: &mut Reader) -> Option<Kind> {
    let is_text = |key: &str| reader.peek(key).is_some_and(Value::is_string);
    let assistant = *owner == Role::Assistant;
    Some(match name {
        name if TEXTS.contains(&name) && is_text("text") => {
            let text = reader.take("text", string)?;
            Kind::Text(Text {
                citations: citations::list(reader, &text),
                logprobs: logprobs(reader, "logprobs"),
                text,
            })
        }
        "refusal" if assistant && is_text("refusal") => Kind::Refusal(Refusal {
            text: reader.take("refusal", string)?,
            logprobs: logprobs(reader, "logprobs"),
        }),
        "output_audio" if assistant => Kind::Media(Box::new(media::read_speech(reader)?)),
        name => Kind::Media(Box::new(media::read_input(name, reader)?)),
    })
}

/// Whether the node belongs into a message. Any other node is an item of its own.
pub(super) fn is_part(node: &Node) -> bool {
    match &node.kind {
        Kind::Text(_) | Kind::Refusal(_) | Kind::Empty => true,
        Kind::Media(media) => media.generated.is_none() || media.medium == Medium::Audio,
        Kind::Opaque(opaque) => opaque.level == OpaqueLevel::Part,
        _ => false,
    }
}

/// Writes a list of parts, or a bare string for one that arrived so. `None` when nothing is left.
pub(super) fn write_all(
    mut nodes: Vec<Node>,
    spelling: Option<&Spelling>,
    losses: &mut Losses,
) -> Result<Option<Value>, Unsupported> {
    if spelling == Some(&Spelling::Plain)
        && let [node] = nodes.as_mut_slice()
        && node.layout(ORIGIN).is_none()
        && node.cache.is_none()
        && let Kind::Text(text) = &mut node.kind
        && text.citations.is_empty()
    {
        return Ok(Some(Value::String(std::mem::take(&mut text.text))));
    }
    let mut parts = Vec::with_capacity(nodes.len());
    for node in nodes {
        write(node, &mut parts, losses)?;
    }
    Ok((!parts.is_empty()).then_some(Value::Array(parts)))
}

/// Writes the parts of a node. A document that is not a file becomes text.
pub(super) fn write(
    mut node: Node,
    parts: &mut Vec<Value>,
    losses: &mut Losses,
) -> Result<(), Unsupported> {
    let native = node.layout(ORIGIN).is_some();
    let layout = node.take_layout(ORIGIN);
    let Node {
        id,
        msg: _,
        role,
        // The message says it for all of its parts.
        agent: _,
        cache,
        // An encoder for a client writes it as an item of its own.
        signature: _,
        kind,
        native: _,
    } = node;
    let mut object = match kind {
        Kind::Text(text) => text_part(text, &role, native, &layout, losses),
        Kind::Refusal(refusal) => {
            let Refusal { text, logprobs } = refusal;
            let mut object = typed("refusal");
            object.put("refusal", text);
            if !logprobs.is_empty() {
                object.put("logprobs", write_logprobs(logprobs));
            }
            object
        }
        Kind::Media(media) if media.generated.is_some() => {
            let mut object = media::write_speech(*media, &layout)?;
            object.put_some("id", id);
            object
        }
        Kind::Media(media) => match document_text(*media, &role, parts, losses)? {
            Some(media) => media::write_input(media, &layout, native)?,
            None => {
                // The marker of the document moves to the last part that it became.
                if let (Some(cache), Some(Value::Object(last))) = (&cache, parts.last_mut()) {
                    write_cache_breakpoint(cache, last);
                }
                return Ok(());
            }
        },
        Kind::Opaque(opaque) if opaque.origin == ORIGIN => {
            parts.push(write_opaque(opaque, cache.as_ref()));
            return Ok(());
        }
        Kind::Opaque(opaque) if opaque.notice => {
            losses.add(Owner::Node, Some(opaque.origin), opaque.name);
            return Ok(());
        }
        Kind::Opaque(_) => return Err(unsupported("a native part of another protocol")),
        _ => return Ok(()),
    };
    if let Some(cache) = &cache {
        write_cache_breakpoint(cache, &mut object);
    }
    parts.push(Value::Object(layout.fill(object)));
    Ok(())
}

fn text_part(
    text: Text,
    role: &Role,
    native: bool,
    layout: &Layout,
    losses: &mut Losses,
) -> Object {
    let Text {
        text,
        citations,
        logprobs,
    } = text;
    let answer = *role == Role::Assistant;
    let default = if answer { "output_text" } else { "input_text" };
    let kind = layout.token("type", |kind| TEXTS.contains(&kind));
    let mut object = typed(kind.unwrap_or(default));
    object.put("text", text);
    let citations = citations::write_all(citations, losses);
    if !citations.is_empty() || (answer && !native) {
        object.put("annotations", citations);
    }
    if !logprobs.is_empty() || (answer && !native) {
        object.put("logprobs", write_logprobs(logprobs));
    }
    object
}

/// Turns a document that holds text into text parts, and gives any other media back.
fn document_text(
    mut media: Media,
    role: &Role,
    parts: &mut Vec<Value>,
    losses: &mut Losses,
) -> Result<Option<Media>, Unsupported> {
    let readable = matches!(media.source, Source::Text { .. } | Source::Blocks { .. });
    let title = media.title.take_if(|_| readable);
    let mut heading = [title, media.context.take()]
        .into_iter()
        .flatten()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if !heading.is_empty() {
        heading.push('\n');
        write(Node::text(role.clone(), heading), parts, losses)?;
    }
    match media.source {
        Source::Text { text } => write(Node::text(role.clone(), text), parts, losses)?,
        Source::Blocks { blocks } => {
            for mut block in blocks {
                block.cache = None;
                write(block, parts, losses)?;
            }
        }
        _ => return Ok(Some(media)),
    }
    Ok(None)
}
