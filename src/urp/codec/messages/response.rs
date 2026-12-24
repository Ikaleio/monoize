//! Reads a complete response, and the parts of it that a stream repeats.

use super::{ORIGIN, blocks, error, usage};
use crate::urp::{
    End, FinishReason, Head, Kind, Message, Native, Node, Reader, Response, Role, Status,
    Transcript,
    codec::Malformed,
    codec::value::{exactly, filled, string, token},
};
use serde_json::Value;

pub fn decode_response(body: Value) -> Result<Response, Malformed> {
    let Value::Object(body) = body else {
        return Err(Malformed::new("messages response must be object"));
    };
    let mut reader = Reader::new(body);
    let failed = reader.peek("type").is_some_and(|kind| kind == "error");
    if !failed && reader.peek("content").is_none() {
        return Err(Malformed::new("messages response has no content"));
    }
    let usage = reader.take("usage", usage::complete);
    if failed {
        let _ = reader.take("type", exactly("error"));
        let mut end = End::new(Status::Failed);
        end.error = Some(reader.take("error", read_error).unwrap_or_default());
        end.usage = usage;
        return Ok(Response {
            head: Head {
                native: Some(Native::new(ORIGIN, reader.finish())),
                ..Head::default()
            },
            output: Transcript::default(),
            end,
        });
    }
    let mut nodes = Vec::new();
    let _ = reader.take_spelled("content", |content| {
        blocks::content(content, &Role::Assistant, &mut nodes).map(|spelling| ((), spelling))
    });
    let mut output = Transcript::default();
    let message = output.open(Message::default());
    for mut node in nodes {
        node.msg = Some(message);
        output.nodes.push(node);
    }
    output.close(message, Role::Assistant);
    let mut end = read_end(&mut reader);
    end.usage = usage;
    let mut head = read_head(&mut reader);
    head.native = Some(Native::new(ORIGIN, reader.finish()));
    let first = output.nodes.iter().find_map(fallback);
    head.requested_model = first.map(|(from, _)| from.to_owned());
    Ok(Response { head, output, end })
}

pub(super) fn read_error(value: Value) -> Result<crate::urp::ApiError, Value> {
    match value {
        Value::Object(object) => Ok(error::read(object)),
        other => Err(other),
    }
}

/// Reads what a message object says at its start.
pub(super) fn read_head(reader: &mut Reader) -> Head {
    let _ = reader.take("type", exactly("message"));
    let _ = reader.take("role", exactly("assistant"));
    Head {
        id: reader.take("id", filled).unwrap_or_default(),
        model: reader.take("model", filled).unwrap_or_default(),
        ..Head::default()
    }
}

/// The models on both sides of a fallback marker: the one that gave up, and the one that goes on.
pub(super) fn fallback(node: &Node) -> Option<(&str, &str)> {
    let Kind::Opaque(marker) = &node.kind else {
        return None;
    };
    let model = |path| marker.body.pointer(path).and_then(Value::as_str);
    (marker.name == "fallback")
        .then(|| model("/from/model").zip(model("/to/model")))
        .flatten()
}

static STOP_REASONS: [(&str, FinishReason); 8] = [
    ("end_turn", FinishReason::Stop),
    ("stop_sequence", FinishReason::StopSequence),
    ("max_tokens", FinishReason::Length),
    ("tool_use", FinishReason::ToolCalls),
    ("refusal", FinishReason::Refusal),
    ("pause_turn", FinishReason::Paused),
    ("model_context_window_exceeded", FinishReason::ContextLimit),
    ("compaction", FinishReason::Compaction),
];

pub(super) fn finish_of(stop_reason: &str) -> FinishReason {
    let known = STOP_REASONS.iter().find(|(name, _)| *name == stop_reason);
    known.map_or_else(
        || FinishReason::from(stop_reason.to_owned()),
        |(_, finish)| finish.clone(),
    )
}

pub(super) fn stop_reason_of(finish: &FinishReason) -> Option<&'static str> {
    let known = STOP_REASONS.iter().find(|(_, known)| known == finish);
    known.map(|(name, _)| *name)
}

/// Reads why the message ended. Everything but a normal stop and a tool call leaves the answer
/// unfinished: a refusal is a classifier that cut it off, and a pause waits for the next request.
pub(super) fn read_end(reader: &mut Reader) -> End {
    let finish = reader.take_spelled("stop_reason", |value| {
        token(value).map(|(name, spelling)| (finish_of(&name), spelling))
    });
    let mut end = End::new(match finish {
        Some(
            FinishReason::Length
            | FinishReason::ContextLimit
            | FinishReason::Refusal
            | FinishReason::Paused
            | FinishReason::Compaction,
        ) => Status::Incomplete,
        _ => Status::Completed,
    });
    end.finish = finish;
    end.stop_sequence = reader.take("stop_sequence", string);
    end
}
