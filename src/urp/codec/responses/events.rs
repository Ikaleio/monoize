//! The names of stream events.

use crate::urp::{BuiltinTool, Kind, ReasoningSurface, ToolSyntax};

pub(super) const PREFIX: &str = "response.";
pub(super) const ITEM_ADDED: &str = "output_item.added";
pub(super) const ITEM_DONE: &str = "output_item.done";
pub(super) const PART_ADDED: &str = "content_part.added";
pub(super) const PART_DONE: &str = "content_part.done";
pub(super) const SUMMARY_ADDED: &str = "reasoning_summary_part.added";
pub(super) const SUMMARY_DONE: &str = "reasoning_summary_part.done";
pub(super) const ANNOTATION: &str = "output_text.annotation.added";
pub(super) const PREVIEW: &str = "image_generation_call.partial_image";
pub(super) const DRAWING: &str = "image_generation_call";
pub(super) const RECORDING: &str = "audio.delta";
pub(super) const TRANSCRIPT: &str = "audio.transcript.delta";

/// Whether an event brings a piece of a recording or of its words. The provider may name no item
/// for it, and then it stays opaque.
pub fn is_sound(name: &str) -> bool {
    let event = name.strip_prefix(PREFIX).unwrap_or(name);
    matches!(event, RECORDING | TRANSCRIPT)
}

/// Words that arrive in pieces. `{subject}.delta` brings one, and `{subject}.done` repeats all of
/// them in the member `whole`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Words {
    pub subject: &'static str,
    pub whole: &'static str,
    pub place: Place,
}

/// Where a node keeps the words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Text,
    Refusal,
    Thought(ReasoningSurface),
    Arguments,
}

pub(super) const TEXT: Words = Words {
    subject: "output_text",
    whole: "text",
    place: Place::Text,
};
pub(super) const REFUSAL: Words = Words {
    subject: "refusal",
    whole: "refusal",
    place: Place::Refusal,
};
pub(super) const RAW_THOUGHT: Words = Words {
    subject: "reasoning_text",
    whole: "text",
    place: Place::Thought(ReasoningSurface::Text),
};
pub(super) const SUMMARY: Words = Words {
    subject: "reasoning_summary_text",
    whole: "text",
    place: Place::Thought(ReasoningSurface::Summary),
};
const FUNCTION: Words = Words {
    subject: "function_call_arguments",
    whole: "arguments",
    place: Place::Arguments,
};
const CUSTOM: Words = Words {
    subject: "custom_tool_call_input",
    whole: "input",
    place: Place::Arguments,
};
const MCP: Words = Words {
    subject: "mcp_call_arguments",
    whole: "arguments",
    place: Place::Arguments,
};

/// The words behind an event name, and whether the event repeats them all.
pub(super) fn words_of(event: &str) -> Option<(Words, bool)> {
    let (subject, step) = event.rsplit_once('.')?;
    let all = [TEXT, REFUSAL, RAW_THOUGHT, SUMMARY, FUNCTION, CUSTOM, MCP];
    let words = all.into_iter().find(|words| words.subject == subject)?;
    match step {
        "delta" => Some((words, false)),
        "done" => Some((words, true)),
        _ => None,
    }
}

/// The words that a call streams.
pub(super) fn arguments_of(kind: &Kind) -> Option<Words> {
    match kind {
        Kind::ToolCall(call) => Some(match call.syntax {
            ToolSyntax::Function => FUNCTION,
            ToolSyntax::Custom => CUSTOM,
        }),
        Kind::BuiltinCall(call) if call.tool == BuiltinTool::Mcp => Some(MCP),
        _ => None,
    }
}

pub(super) fn thought(surface: ReasoningSurface) -> Words {
    match surface {
        ReasoningSurface::Text => RAW_THOUGHT,
        ReasoningSurface::Summary => SUMMARY,
    }
}

/// The member that holds the position of a part of a thought.
pub(super) fn position_of(surface: ReasoningSurface) -> &'static str {
    match surface {
        ReasoningSurface::Text => "content_index",
        ReasoningSurface::Summary => "summary_index",
    }
}
