//! Reads the members of a message, which a request and a response share.

use super::{
    ORIGIN, calls, citations, content, controls, google_signature, reasoning, seen, tools,
};
use crate::urp::{
    ConfigUpdate, FileScope, Generated, Kind, Media, MediaUse, Medium, Node, Reader, Refusal, Role,
    Slot, Source, Spelling, ToolChange, ToolEntry,
    codec::media::is_base64,
    codec::value::{filled, signed, string},
};
use serde_json::Value;

/// Reads the nodes of a message in the order that a transcript wants.
pub(super) fn read(reader: &mut Reader, role: &Role) -> Vec<Node> {
    if *role != Role::Assistant {
        let mut nodes = read_content(reader, role);
        nodes.extend(config_update(reader, role));
        return nodes;
    }
    let mut nodes = reasoning::read(reader);
    let mut words = read_content(reader, role);
    cite(reader, &mut words);
    nodes.extend(words);
    nodes.extend(reader.take("refusal", filled).map(refusal));
    nodes.extend(images(reader));
    nodes.extend(audio(reader));
    let calls = reader.list(calls::CALLS, |value| {
        Ok((calls::read(value), Slot::Typed(Spelling::Plain)))
    });
    nodes.extend(calls.unwrap_or_default());
    nodes.extend(calls::read_function_call(reader));
    nodes
}

pub(super) fn read_content(reader: &mut Reader, role: &Role) -> Vec<Node> {
    let mut nodes = Vec::new();
    let _ = reader.take_spelled("content", |value| {
        content::content(value, role, &mut nodes).map(|spelling| ((), spelling))
    });
    nodes
}

pub(super) fn refusal(text: String) -> Node {
    let refusal = Refusal {
        text,
        logprobs: Vec::new(),
    };
    Node::new(Role::Assistant, Kind::Refusal(refusal))
}

/// Attaches the annotations and the signature of the message. Ranges count from the start of the
/// message, so they only fit a node that is all of its text.
fn cite(reader: &mut Reader, nodes: &mut [Node]) {
    let mut texts = nodes
        .iter_mut()
        .filter(|node| matches!(node.kind, Kind::Text(_)));
    let (Some(node), None) = (texts.next(), texts.next()) else {
        return;
    };
    node.signature = google_signature(reader);
    if let Kind::Text(text) = &mut node.kind
        && reader.peek("annotations").is_some()
    {
        text.citations = citations::list(reader, text.text.chars().count() as u64);
    }
}

pub(super) fn images(reader: &mut Reader) -> Vec<Node> {
    if !matches!(reader.peek("images"), Some(Value::Array(images)) if !images.is_empty()) {
        return Vec::new();
    }
    let images = reader.list("images", |value| {
        let node = content::part(value, &Role::Assistant);
        match node.kind {
            Kind::Opaque(opaque) => Err(opaque.body),
            _ => Ok((node, Slot::Typed(Spelling::Plain))),
        }
    });
    images.unwrap_or_default()
}

/// Reads generated speech, or the id of speech from an earlier answer.
fn audio(reader: &mut Reader) -> Option<Node> {
    let audio = reader.peek("audio")?;
    let data = audio.get("data").and_then(Value::as_str);
    let inline = data.is_some_and(is_base64);
    if !inline && !audio.get("id").is_some_and(Value::is_string) {
        return None;
    }
    reader.take_slot("audio", |value| {
        let Value::Object(object) = value else {
            return Err(value);
        };
        let mut audio = Reader::new(object);
        let mut id = audio.take("id", filled);
        let source = match audio.take("data", string).filter(|_| inline) {
            Some(data) => Source::Inline { data },
            None => Source::File {
                id: id.take().unwrap_or_default(),
                scope: FileScope::new(ORIGIN),
            },
        };
        let mut node = speech(
            source,
            Generated {
                transcript: audio.take("transcript", string),
                expires_at: audio.take("expires_at", signed),
                ..Generated::default()
            },
        );
        node.id = id;
        let node = node.with_native(ORIGIN, audio.finish());
        Ok((node, Slot::Typed(Spelling::Plain)))
    })
}

pub(super) fn speech(source: Source, generated: Generated) -> Node {
    Node::new(
        Role::Assistant,
        Kind::Media(Box::new(Media {
            medium: Medium::Audio,
            source,
            // The request chose the format, and the answer does not repeat it.
            media_type: None,
            filename: None,
            title: None,
            context: None,
            detail: None,
            purpose: MediaUse::Content,
            generated: Some(generated),
            thought: false,
        })),
    )
}

/// Reads the tools that Kimi adds with a message, and the controls that OpenRouter changes with one.
fn config_update(reader: &mut Reader, role: &Role) -> Option<Node> {
    if *role == Role::Tool {
        return None;
    }
    let tools: Vec<ToolEntry> = tools::list(reader)
        .into_iter()
        .map(|tool| ToolEntry::Define(Box::new(tool)))
        .collect();
    let changes = reader
        .peek("configuration_update")
        .is_some_and(|update| update.get("reasoning").is_some_and(Value::is_object));
    let reasoning = changes
        .then(|| {
            reader.object("configuration_update", |update| {
                update.object("reasoning", controls::read_reasoning)
            })
        })
        .flatten()
        .flatten();
    if tools.is_empty() && reasoning.is_none() {
        return None;
    }
    let update = ConfigUpdate {
        tools: (!tools.is_empty()).then_some(ToolChange::Edit {
            add: tools,
            remove: Vec::new(),
        }),
        reasoning,
        ..ConfigUpdate::default()
    };
    Some(Node::new(
        role.clone(),
        Kind::ConfigUpdate(Box::new(update)),
    ))
}

/// The role behind the name in a message.
pub(super) fn role_of(name: &str) -> Role {
    match name {
        "function" => Role::Tool,
        name => Role::from(name.to_owned()),
    }
}

pub(super) fn role(reader: &Reader) -> Option<Role> {
    seen(reader, "role").map(role_of)
}
