//! Stateless wire delta and completion emitters for OpenAI Responses stream nodes (STR-15).

use super::items;
use super::nodes::{NodeState, Streamed};
use super::reasoning;
use super::wire::{Wire, with_delta_wire_fields};
use crate::error::AppResult;
use crate::urp::stream_helpers::responses_text_delta_payload;
use crate::urp::{
    AudioSource, Citation, MediaMetadata, Node, NodeDelta, NodeHeader, ProviderProtocol,
    TokenLogprob, ToolCallType,
};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Wire coordinates of one node's sub-lifecycle.
pub(super) struct Coordinates {
    pub(super) item_id: String,
    pub(super) output_index: usize,
    pub(super) content_index: u32,
}

impl Coordinates {
    /// The members that address a message content part.
    pub(super) fn part_payload(&self) -> Value {
        json!({
            "item_id": self.item_id,
            "output_index": self.output_index,
            "content_index": self.content_index,
        })
    }
}

fn arguments_event_names(custom: bool) -> (&'static str, &'static str, &'static str) {
    if custom {
        (
            "response.custom_tool_call_input.delta",
            "response.custom_tool_call_input.done",
            "input",
        )
    } else {
        (
            "response.function_call_arguments.delta",
            "response.function_call_arguments.done",
            "arguments",
        )
    }
}

/// The wire deltas of one payload fragment of a visible node; `streamed` records what they
/// carried (STR-15).
pub(super) async fn emit_delta(
    wire: &mut Wire,
    at: &Coordinates,
    state: &mut NodeState,
    delta: NodeDelta,
    extra_body: &HashMap<String, Value>,
) -> AppResult<()> {
    let streamed = &mut state.streamed;
    match delta {
        NodeDelta::Text {
            logprobs,
            citations,
            content,
            ..
        } => {
            text_delta(
                wire,
                at,
                streamed,
                TextDelta {
                    content: &content,
                    citations: &citations,
                    logprobs: &logprobs,
                },
                extra_body,
            )
            .await
        }
        NodeDelta::Refusal { content, .. } => {
            streamed.text.push_str(&content);
            wire.delta(
                "response.refusal.delta",
                with_delta_wire_fields(at.part_payload(), extra_body),
                &content,
            )
            .await
        }
        NodeDelta::Reasoning {
            metadata,
            content,
            encrypted,
            summary,
            source,
        } => {
            let delta = reasoning::ReasoningDelta {
                metadata: &metadata,
                content: content.as_deref(),
                summary: summary.as_deref(),
                encrypted,
                source: source.as_deref(),
            };
            reasoning::delta(
                wire,
                &at.item_id,
                at.output_index,
                streamed,
                delta,
                extra_body,
            )
            .await
        }
        NodeDelta::ToolCallArguments { arguments } => {
            emit_arguments_delta(wire, at, state, &arguments, extra_body).await
        }
        NodeDelta::Audio {
            metadata,
            source: AudioSource::Base64 { data, media_type },
        } => {
            emit_audio_delta(
                wire,
                at,
                streamed,
                AudioDelta {
                    metadata: *metadata,
                    data,
                    media_type,
                },
                extra_body,
            )
            .await
        }
        NodeDelta::ProviderItem { .. }
        | NodeDelta::Image { .. }
        | NodeDelta::Audio { .. }
        | NodeDelta::File { .. } => Ok(()),
    }
}

async fn emit_arguments_delta(
    wire: &mut Wire,
    at: &Coordinates,
    state: &mut NodeState,
    arguments: &str,
    extra_body: &HashMap<String, Value>,
) -> AppResult<()> {
    let custom = matches!(
        state.header,
        NodeHeader::ToolCall {
            tool_type: ToolCallType::Custom,
            ..
        }
    );
    state.streamed.text.push_str(arguments);
    let event_name = arguments_event_names(custom).0;
    let obfuscation = extra_body.get("obfuscation");
    if obfuscation.is_none_or(Value::is_string)
        && wire
            .try_fast_arguments_delta(
                event_name,
                &at.item_id,
                at.output_index,
                arguments,
                obfuscation.and_then(Value::as_str),
            )
            .await?
    {
        return Ok(());
    }
    let template = json!({ "item_id": at.item_id, "output_index": at.output_index });
    wire.delta(
        event_name,
        with_delta_wire_fields(template, extra_body),
        arguments,
    )
    .await
}

struct AudioDelta {
    metadata: MediaMetadata,
    data: String,
    media_type: String,
}

async fn emit_audio_delta(
    wire: &mut Wire,
    at: &Coordinates,
    streamed: &mut Streamed,
    audio: AudioDelta,
    extra_body: &HashMap<String, Value>,
) -> AppResult<()> {
    let mut template = with_delta_wire_fields(at.part_payload(), extra_body);
    if let Some(id) = audio.metadata.reference_id {
        template["audio_id"] = Value::String(id);
    }
    if let Some(expires_at) = audio.metadata.expires_at {
        template["expires_at"] = json!(expires_at);
    }
    let transcript = audio.metadata.transcript.filter(|text| !text.is_empty());
    if !audio.data.is_empty() {
        streamed.text.push_str(&audio.data);
        // Each fragment stays whole: clients decode audio deltas one by one.
        let mut payload = if transcript.is_some() {
            template.clone()
        } else {
            std::mem::take(&mut template)
        };
        payload["delta"] = Value::String(audio.data);
        payload["media_type"] = Value::String(audio.media_type);
        wire.event("response.audio.delta", payload).await?;
    }
    if let Some(transcript) = transcript {
        streamed
            .audio_transcript
            .get_or_insert_default()
            .push_str(&transcript);
        wire.delta("response.audio.transcript.delta", template, &transcript)
            .await?;
    }
    Ok(())
}

struct TextDelta<'a> {
    content: &'a str,
    citations: &'a [Citation],
    logprobs: &'a Option<Vec<TokenLogprob>>,
}

async fn text_delta(
    wire: &mut Wire,
    at: &Coordinates,
    streamed: &mut Streamed,
    text: TextDelta<'_>,
    extra_body: &HashMap<String, Value>,
) -> AppResult<()> {
    let annotations = crate::urp::citations::encode(text.citations, ProviderProtocol::Responses, 0);
    let first = streamed.annotations;
    streamed.annotations += annotations.len();
    for (offset, annotation) in annotations.into_iter().enumerate() {
        emit_annotation(wire, at, first + offset, annotation).await?;
    }
    // STR3g: an annotation-only delta carries no text delta.
    if text.content.is_empty() && !text.citations.is_empty() {
        return Ok(());
    }
    streamed.text.push_str(text.content);
    let scores = crate::urp::logprobs::valid(text.logprobs, text.content);
    let obfuscation = extra_body.get("obfuscation");
    if scores.is_none()
        && obfuscation.is_none_or(Value::is_string)
        && wire
            .try_fast_text_delta(
                &at.item_id,
                at.output_index,
                at.content_index,
                text.content,
                extra_body.get("phase").and_then(Value::as_str),
                obfuscation.and_then(Value::as_str),
            )
            .await?
    {
        return Ok(());
    }
    let payload = with_delta_wire_fields(
        responses_text_delta_payload(
            extra_body.get("phase").and_then(Value::as_str),
            &json!({ "id": at.item_id }),
            at.output_index as u64,
            u64::from(at.content_index),
        ),
        extra_body,
    );
    wire.text_delta(payload, text.content, scores).await
}

async fn emit_annotation(
    wire: &mut Wire,
    at: &Coordinates,
    annotation_index: usize,
    annotation: Value,
) -> AppResult<()> {
    let payload = json!({
        "item_id": at.item_id,
        "output_index": at.output_index,
        "content_index": at.content_index,
        "annotation_index": annotation_index,
        "annotation": annotation,
    });
    wire.event("response.output_text.annotation.added", payload)
        .await
}

pub(super) struct TextDone<'a> {
    pub(super) logprobs: &'a Option<Vec<TokenLogprob>>,
    pub(super) citations: &'a [Citation],
    pub(super) content: &'a str,
    /// `phase` of the upstream done event (STR3m).
    pub(super) phase: Option<&'a str>,
}

/// STR-15: the text suffix and annotations no delta carried, then `output_text.done`.
pub(super) async fn finish_text(
    wire: &mut Wire,
    at: &Coordinates,
    streamed: &Streamed,
    text: TextDone<'_>,
) -> AppResult<()> {
    let item = json!({ "id": at.item_id });
    let (output_index, content_index) = (at.output_index as u64, u64::from(at.content_index));
    if let Some(suffix) = text
        .content
        .strip_prefix(streamed.text.as_str())
        .filter(|suffix| !suffix.is_empty())
    {
        // Scores align with the whole text only; a suffix of streamed text carries none.
        let scores = streamed
            .text
            .is_empty()
            .then(|| crate::urp::logprobs::valid(text.logprobs, text.content))
            .flatten();
        let payload = responses_text_delta_payload(None, &item, output_index, content_index);
        wire.text_delta(payload, suffix, scores).await?;
    }
    let annotations = crate::urp::citations::encode(text.citations, ProviderProtocol::Responses, 0);
    for (index, annotation) in annotations
        .into_iter()
        .enumerate()
        .skip(streamed.annotations)
    {
        emit_annotation(wire, at, index, annotation).await?;
    }
    let mut payload = responses_text_delta_payload(text.phase, &item, output_index, content_index);
    payload["text"] = json!(text.content);
    payload["logprobs"] = crate::urp::logprobs::encode_openai(
        crate::urp::logprobs::valid(text.logprobs, text.content).unwrap_or_default(),
    );
    wire.event("response.output_text.done", payload).await
}

pub(super) async fn finish_refusal(
    wire: &mut Wire,
    at: &Coordinates,
    streamed: &str,
    content: &str,
) -> AppResult<()> {
    let coordinates = at.part_payload();
    if let Some(suffix) = content
        .strip_prefix(streamed)
        .filter(|suffix| !suffix.is_empty())
    {
        wire.delta("response.refusal.delta", coordinates.clone(), suffix)
            .await?;
    }
    let mut payload = coordinates;
    payload["refusal"] = json!(content);
    wire.event("response.refusal.done", payload).await
}

/// The audio and transcript suffixes no delta carried, then their done events.
pub(super) async fn finish_audio(
    wire: &mut Wire,
    at: &Coordinates,
    streamed: &Streamed,
    data: &str,
    transcript: Option<&str>,
) -> AppResult<()> {
    if let Some(suffix) = data
        .strip_prefix(streamed.text.as_str())
        .filter(|suffix| !suffix.is_empty())
    {
        let mut payload = at.part_payload();
        payload["delta"] = json!(suffix);
        wire.event("response.audio.delta", payload).await?;
    }
    wire.event("response.audio.done", at.part_payload()).await?;
    let Some(transcript) = transcript else {
        return Ok(());
    };
    if let Some(suffix) = transcript
        .strip_prefix(streamed.audio_transcript.as_deref().unwrap_or_default())
        .filter(|suffix| !suffix.is_empty())
    {
        wire.delta("response.audio.transcript.delta", at.part_payload(), suffix)
            .await?;
    }
    let mut payload = at.part_payload();
    payload["transcript"] = json!(transcript);
    wire.event("response.audio.transcript.done", payload).await
}

/// STR3h: the argument suffix no delta carried, then exactly one arguments done event.
pub(super) async fn finish_arguments(
    wire: &mut Wire,
    item_id: &str,
    output_index: usize,
    state: &NodeState,
    node: &Node,
) -> AppResult<()> {
    let Node::ToolCall {
        tool_type,
        call_id,
        name,
        arguments,
        ..
    } = node
    else {
        return Ok(());
    };
    let custom = *tool_type == ToolCallType::Custom;
    let arguments = items::wire_arguments(custom, arguments, &state.streamed.text);
    let (delta_name, done_name, field) = arguments_event_names(custom);
    if let Some(suffix) = arguments
        .strip_prefix(state.streamed.text.as_str())
        .filter(|suffix| !suffix.is_empty())
    {
        let template = json!({ "item_id": item_id, "output_index": output_index });
        wire.delta(delta_name, template, suffix).await?;
    }
    let mut payload = json!({
        (field): arguments,
        "item_id": item_id,
        "output_index": output_index,
    });
    let fields = &wire.native_fields[done_name];
    if fields["call_id"].as_bool() == Some(true) {
        payload["call_id"] = json!(call_id);
    }
    if fields["name"].as_bool() == Some(true) {
        payload["name"] = json!(name);
    }
    wire.event(done_name, payload).await
}
