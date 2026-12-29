//! Reads a request.

use super::{ORIGIN, blocks, context, tools};
use crate::urp::{
    CachePlacement, Compact, ConfigUpdate, Effort, Fallback, FallbackModel, Kind, Message, Native,
    Node, Place, Reader, ReasoningConfig, ReasoningMode, Request, ResponseFormat, Role, Slot,
    Spelling, Tier, Transcript,
    codec::value::{
        boolean, exactly, filled, is_filled, json_schema, number, string, strings, token, unsigned,
    },
    codec::{Malformed, cache_control},
};
use serde_json::{Map, Value};

pub fn decode_request(body: Value) -> Result<Request, Malformed> {
    let Value::Object(body) = body else {
        return Err(Malformed::new("messages request must be object"));
    };
    let mut reader = Reader::new(body);
    let model = reader
        .take("model", filled)
        .ok_or_else(|| Malformed::new("missing model"))?;
    let tools = tools::list(&mut reader);
    let (tool_choice, parallel_tool_calls) = tools::read_choice(&mut reader, &tools);
    let mut request = Request {
        model,
        input: conversation(&mut reader)?,
        stream: reader.take("stream", boolean),
        max_output_tokens: reader.take("max_tokens", unsigned),
        temperature: reader.take("temperature", number),
        top_p: reader.take("top_p", number),
        top_k: reader.take("top_k", number),
        stop: reader
            .take_spelled("stop_sequences", strings)
            .unwrap_or_default(),
        tools,
        tool_choice,
        parallel_tool_calls,
        fallback: fallback(&mut reader),
        ..Request::default()
    };
    request.compaction = compaction(&mut reader, &mut request.context_edits);
    request.service.tier = reader.take_spelled("service_tier", |value| {
        token(value).map(|(name, spelling)| (Tier::read(ORIGIN, &name), spelling))
    });
    request.service.speed = reader.take("speed", filled);
    request.service.region = reader.take("inference_geo", filled);
    request.user = reader
        .group("metadata", |metadata| metadata.take("user_id", string))
        .flatten();
    if let Some(marker) = cache_control(&mut reader) {
        request.cache.placement = Some(CachePlacement::Implicit);
        request.cache.ttl = marker.ttl;
    }
    reasoning(&mut reader, &mut request);
    thread(&mut reader, &mut request);
    request.native = Some(Native::new(ORIGIN, reader.finish()));
    Ok(request)
}

fn conversation(reader: &mut Reader) -> Result<Transcript, Malformed> {
    let mut transcript = Transcript::default();
    let mut nodes = Vec::new();
    let _ = reader.take_spelled("system", |value| {
        blocks::content(value, &Role::System, &mut nodes).map(|spelling| ((), spelling))
    });
    if !nodes.is_empty() {
        let message = Message {
            place: Place::Instructions,
            ..Message::default()
        };
        transcript.add(message, nodes);
    }
    let messages = reader
        .take("messages", |value| match value {
            Value::Array(messages) => Ok(messages),
            other => Err(other),
        })
        .ok_or_else(|| Malformed::new("missing messages"))?;
    for value in messages {
        let Value::Object(object) = value else {
            return Err(Malformed::new("Messages message must be an object"));
        };
        read_message(object, &mut transcript)?;
    }
    Ok(transcript)
}

fn read_message(object: Map<String, Value>, transcript: &mut Transcript) -> Result<(), Malformed> {
    let mut reader = Reader::new(object);
    let role = reader
        .take("role", filled)
        .map(Role::from)
        .ok_or_else(|| Malformed::new("messages: each message requires a string role"))?;
    let mut nodes = Vec::new();
    let _ = reader.take_spelled("content", |value| {
        blocks::content(value, &role, &mut nodes).map(|spelling| ((), spelling))
    });
    let until_next_user = reader
        .take("clear_at", exactly("next_user_message"))
        .is_some();
    if role != Role::Assistant
        && reader
            .peek("output_config")
            .is_some_and(|config| is_filled(config.get("effort")))
    {
        let effort = reader
            .object("output_config", |config| config.take("effort", filled))
            .flatten();
        let update = ConfigUpdate {
            reasoning: Some(ReasoningConfig {
                effort: effort.map(Effort::from),
                ..ReasoningConfig::default()
            }),
            turn_only: true,
            ..ConfigUpdate::default()
        };
        nodes.push(Node::new(
            role.clone(),
            Kind::ConfigUpdate(Box::new(update)),
        ));
    }
    if nodes.is_empty() {
        nodes.push(Node::new(role, Kind::Empty));
    }
    let message = Message {
        id: reader.take("id", filled),
        until_next_user,
        native: Some(Native::new(ORIGIN, reader.finish())),
        ..Message::default()
    };
    transcript.add(message, nodes);
    Ok(())
}

fn reasoning(reader: &mut Reader, request: &mut Request) {
    let mut config = reader.object("thinking", |thinking| ReasoningConfig {
        mode: thinking.take("type", filled).map(ReasoningMode::from),
        budget_tokens: thinking.take("budget_tokens", unsigned),
        display: thinking.take("display", filled),
        ..ReasoningConfig::default()
    });
    reader.group("output_config", |output| {
        if let Some(effort) = output.take("effort", filled) {
            config.get_or_insert_default().effort = Some(Effort::from(effort));
        }
        request.response_format = response_format(output);
    });
    request.reasoning = config;
}

fn response_format(output: &mut Reader) -> Option<ResponseFormat> {
    let format = output.peek("format")?;
    if format.get("type")? != "json_schema" || !format.get("schema")?.is_object() {
        return None;
    }
    output
        .object("format", |format| {
            let _ = format.take("type", exactly("json_schema"));
            format.take("schema", json_schema)
        })
        .flatten()
        .map(|schema| ResponseFormat::JsonSchema {
            name: None,
            description: None,
            schema,
            strict: None,
        })
}

/// A thread keeps the conversation at the provider.
fn thread(reader: &mut Reader, request: &mut Request) {
    let Some(thread) = reader.peek("thread") else {
        return;
    };
    match thread.get("type").and_then(Value::as_str) {
        Some("create") => {
            reader.object("thread", |thread| {
                let _ = thread.take("type", exactly("create"));
            });
            request.history.store = Some(true);
        }
        Some("continue") if is_filled(thread.get("previous_message_id")) => {
            request.history.previous_id = reader
                .object("thread", |thread| {
                    let _ = thread.take("type", exactly("continue"));
                    thread.take("previous_message_id", filled)
                })
                .flatten();
        }
        _ => {}
    }
}

fn fallback(reader: &mut Reader) -> Option<Fallback> {
    if reader.take("fallbacks", exactly("default")).is_some() {
        return Some(Fallback::Provider);
    }
    let named = |entry: &Value| is_filled(entry.get("model"));
    let models = reader.peek("fallbacks")?.as_array()?;
    if models.is_empty() || !models.iter().all(named) {
        return None;
    }
    let models = reader.list("fallbacks", |value| {
        let Value::Object(object) = value else {
            return Err(value);
        };
        let mut entry = Reader::new(object);
        let model = entry.take("model", filled).unwrap_or_default();
        let native = Some(Native::new(ORIGIN, entry.finish()));
        Ok((
            FallbackModel { model, native },
            Slot::Typed(Spelling::Plain),
        ))
    });
    models.map(Fallback::Models)
}

/// The type of the context edit that summarizes a long conversation.
pub(super) const COMPACT_EDIT: &str = "compact_20260112";

fn compaction(reader: &mut Reader, edits: &mut Vec<crate::urp::ContextEdit>) -> Option<Compact> {
    if reader
        .peek("compaction")
        .is_some_and(|value| value.get("type").is_some_and(|kind| kind == "summarize"))
    {
        return reader.object("compaction", |compaction| {
            let _ = compaction.take("type", exactly("summarize"));
            Compact::Now {
                instructions: compaction.take("instructions", string),
            }
        });
    }
    let mut compact = None;
    reader.group("context_management", |context| {
        let _ = context.list("edits", |edit| {
            if edit.get("type").is_some_and(|kind| kind == COMPACT_EDIT) {
                let (action, slot) = read_compact_edit(edit, compact.is_some())?;
                compact = Some(action);
                Ok(((), slot))
            } else {
                let (action, slot) = context::read(edit)?;
                edits.push(action);
                Ok(((), slot))
            }
        });
    });
    compact
}

/// Reads the first compact edit. A second one stays in the layout.
fn read_compact_edit(edit: Value, seen: bool) -> Result<(Compact, Slot), Value> {
    let readable = !seen
        && edit.get("trigger").is_none_or(|trigger| {
            trigger
                .get("type")
                .is_some_and(|kind| kind == "input_tokens")
                && trigger.get("value").is_some_and(Value::is_u64)
        });
    match edit {
        Value::Object(object) if readable => {
            let mut edit = Reader::new(object);
            let _ = edit.take_spelled("type", token);
            let input_tokens = edit.object("trigger", |trigger| {
                let _ = trigger.take("type", exactly("input_tokens"));
                trigger.take("value", unsigned)
            });
            let compact = Compact::At {
                input_tokens: input_tokens.flatten(),
            };
            Ok((compact, Slot::Object(edit.finish())))
        }
        other => Err(other),
    }
}
