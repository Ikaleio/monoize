//! Cross-frame state of one upstream Gemini stream and the handler of each frame member
//! (GEM-8, GEM-10, PG5b, PG5b1, PG5d).

use super::super::{EventTx, StreamDecodeRequest};
use super::candidate::{CandidateAccumulator, frame_text_scores};
use super::convert::{
    decode_error, initial_delta, is_appendable, node_delta, node_header, restore_custom_bridge_call,
};
use super::fast_path::FastGeminiTextDelta;
use super::grounding::FrameParts;
use super::partial_args::{PartialArgs, will_continue};
use crate::error::{AppError, AppResult};
use crate::urp::decode::gemini::{
    append_fragment, content_parts, continuation_carrier, continuation_token, decode_part,
    is_signature_carrier, native_finish_reason, node_extra, parse_usage, preserve_empty_candidates,
    project_response_node, prompt_block_reason, prompt_refusal, response_outcome,
    selected_candidate, text_bytes,
};
use crate::urp::decode::split_extra;
use crate::urp::stream_metrics::{
    StreamRuntimeMetrics, StreamTerminalError, mark_stream_ttfb_if_needed,
    record_observed_upstream_response_model, record_stream_done_sentinel,
    record_stream_response_billing_fields, record_stream_terminal_event,
    record_stream_upstream_terminal_error, record_stream_usage_if_present,
    record_visible_stream_event_delta,
};
use crate::urp::usage::parse_usage_from_gemini_object;
use crate::urp::{
    FinishReason, GEMINI_CONTENT_EXTRA_KEY, GEMINI_FRAME_KEY, Node, NodeDelta, OrdinaryRole,
    ResponseStatus, StreamErrorDetail, TerminalNode, ToolCallType, UrpStreamEvent, Usage,
    is_internal_key,
};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Mutex;

/// What the driver loop does after one SSE data payload.
pub(super) enum Flow {
    Continue,
    /// The upstream sent the `[DONE]` sentinel.
    Done,
}

pub(super) struct GeminiStreamState {
    custom_tool_names: HashSet<String>,
    request_model: String,
    tx: EventTx,
    runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    started_at: Option<Instant>,
    response_id: String,
    response_started: bool,
    /// GEM-5: the candidate index selected in the first candidate-bearing frame.
    candidate_index: Option<u64>,
    /// Every announced node at its node index.
    output: Vec<Node>,
    /// The text or thought that later frames may still extend, annotate, or score. Every other
    /// node except `partial_call` already received its `NodeDone`.
    open: Option<usize>,
    /// The call whose arguments are still streaming, with its node index.
    partial_call: Option<(usize, PartialArgs)>,
    /// Events of the current frame. They leave when the whole frame is decoded, because its
    /// citations can belong to text that the same frame completes.
    events: Vec<UrpStreamEvent>,
    /// Number of citations of the `open` Text node that deltas already carried.
    sent_citations: usize,
    /// Set by the native finish reason or a prompt block; content after it is ignored.
    finish_reason: Option<FinishReason>,
    /// Latest cumulative `usageMetadata` snapshot.
    usage: Option<Usage>,
    extra_body: HashMap<String, Value>,
    candidate: CandidateAccumulator,
    pending_visible_output_bytes: u64,
    recorded_model: Option<String>,
}

impl GeminiStreamState {
    pub(super) fn new(
        urp: &StreamDecodeRequest,
        tx: EventTx,
        started_at: Option<Instant>,
        runtime_metrics: Option<Arc<Mutex<StreamRuntimeMetrics>>>,
    ) -> Self {
        Self {
            custom_tool_names: urp.messages_custom_tool_names.clone(),
            request_model: urp.model.clone(),
            tx,
            runtime_metrics,
            started_at,
            response_id: format!("resp_{}", uuid::Uuid::new_v4()),
            response_started: false,
            candidate_index: None,
            output: Vec::new(),
            open: None,
            partial_call: None,
            events: Vec::new(),
            sent_citations: 0,
            finish_reason: None,
            usage: None,
            extra_body: HashMap::new(),
            candidate: CandidateAccumulator::default(),
            pending_visible_output_bytes: 0,
            recorded_model: None,
        }
    }

    pub(super) fn pop_local(&mut self) -> Option<UrpStreamEvent> {
        self.tx.pop_local()
    }

    pub(super) async fn flush_visible_output_bytes(&mut self) {
        super::super::flush_visible_bytes(
            &mut self.pending_visible_output_bytes,
            &self.runtime_metrics,
        )
        .await;
    }

    /// A finish reason or prompt block established terminal completion (GEM-10).
    pub(super) fn completed(&self) -> bool {
        self.finish_reason.is_some()
    }

    /// Queues a delta of native content and records its visible text for stream metrics.
    async fn push_content_delta(
        &mut self,
        node_index: usize,
        delta: NodeDelta,
        extra_body: HashMap<String, Value>,
    ) {
        let event = node_delta(node_index, delta, extra_body);
        record_visible_stream_event_delta(&self.runtime_metrics, &event).await;
        self.events.push(event);
    }

    /// Sends the queued events. New citations precede the completion of their Text node; those
    /// of the open Text node follow the frame.
    async fn flush(&mut self) {
        for mut event in std::mem::take(&mut self.events) {
            if let UrpStreamEvent::NodeDone {
                node_index,
                node: Node::Text { citations, .. },
                ..
            } = &mut event
            {
                let index = *node_index as usize;
                self.send_new_citations(index).await;
                self.sent_citations = 0;
                if let Node::Text {
                    citations: current, ..
                } = &self.output[index]
                {
                    citations.clone_from(current);
                }
            }
            let _ = self.tx.send(event).await;
        }
        if let Some(index) = self.open {
            self.send_new_citations(index).await;
        }
    }

    async fn send_new_citations(&mut self, index: usize) {
        let Node::Text { citations, .. } = &self.output[index] else {
            return;
        };
        let new = &citations[self.sent_citations..];
        if new.is_empty() {
            return;
        }
        let delta = NodeDelta::Text {
            content: String::new(),
            signature: None,
            citations: new.to_vec(),
            logprobs: None,
        };
        self.sent_citations = citations.len();
        let _ = self.tx.send(node_delta(index, delta, HashMap::new())).await;
    }

    pub(super) async fn on_sse_data(
        &mut self,
        data: crate::payload::sse::FrameData,
    ) -> AppResult<Flow> {
        mark_stream_ttfb_if_needed(&mut self.started_at, &self.runtime_metrics).await;
        if data.is_done() {
            record_stream_done_sentinel(&self.runtime_metrics).await;
            return Ok(Flow::Done);
        }
        if self.response_started
            && self.finish_reason.is_none()
            && self.partial_call.is_none()
            && let Some(open_index) = self.open.filter(|&index| index + 1 == self.output.len())
            && matches!(
                self.output.get(open_index),
                Some(Node::Text {
                    signature: None,
                    role: OrdinaryRole::Assistant,
                    ..
                })
            )
            && let Some(raw) = data.as_bytes_slice()
            && let Ok(fast) = serde_json::from_slice::<FastGeminiTextDelta<'_>>(raw)
            && self.candidate_index == Some(fast.candidate_index)
        {
            if let Some(model) = fast.model_version.as_deref()
                && !model.is_empty()
                && self.recorded_model.as_deref() != Some(model)
            {
                self.recorded_model = Some(model.to_owned());
                record_observed_upstream_response_model(&self.runtime_metrics, model, true).await;
            }
            let text = fast.text.into_owned();
            if let Node::Text { content, .. } = &mut self.output[open_index] {
                content.push_str(&text);
            }
            self.pending_visible_output_bytes = self
                .pending_visible_output_bytes
                .saturating_add(text.len() as u64);
            let delta = NodeDelta::Text {
                content: text,
                signature: None,
                citations: Vec::new(),
                logprobs: None,
            };
            let _ = self
                .tx
                .send(node_delta(open_index, delta, HashMap::new()))
                .await;
            return Ok(Flow::Continue);
        }
        let frame: Value = data.into_json().map_err(|(error, _)| decode_error(error))?;
        let result = self.on_frame(frame).await;
        self.flush().await;
        result.map(|()| Flow::Continue)
    }

    async fn on_frame(&mut self, frame: Value) -> AppResult<()> {
        if let Some(error) = frame.get("error").filter(|error| !error.is_null()) {
            return Err(self.native_error(error).await);
        }
        let obj = frame
            .as_object()
            .ok_or_else(|| decode_error("Gemini stream event must be an object".into()))?;
        record_stream_response_billing_fields(self.runtime_metrics.as_deref(), &frame).await;
        if let Some(native) = obj.get("usageMetadata").and_then(Value::as_object) {
            self.usage = Some(parse_usage(native).map_err(decode_error)?);
        }
        record_stream_usage_if_present(
            &self.runtime_metrics,
            parse_usage_from_gemini_object(&frame),
        )
        .await;
        if let Some(model) = obj.get("modelVersion").and_then(Value::as_str)
            && !model.is_empty()
            && self.recorded_model.as_deref() != Some(model)
        {
            self.recorded_model = Some(model.to_owned());
            record_observed_upstream_response_model(&self.runtime_metrics, model, true).await;
        }
        let control_frame = !obj.contains_key("candidates") && !obj.contains_key("error");
        if control_frame {
            // Prompt feedback belongs to the terminal snapshot, including on blocked prompts.
            if let Some(feedback) = obj.get("promptFeedback") {
                self.extra_body
                    .insert("promptFeedback".into(), feedback.clone());
            }
        } else {
            self.extra_body.extend(split_extra(
                obj,
                &["candidates", "usageMetadata", "responseId", "modelVersion"],
            ));
        }
        if !self.response_started {
            self.start_response(obj);
        }
        let candidate = self.select_candidate(&frame);
        let mut frame_parts = FrameParts::new();
        if self.finish_reason.is_none() {
            if let Some(candidate) = candidate
                && let Some(content) = candidate.get("content").and_then(Value::as_object)
            {
                let start = self.events.len();
                frame_parts = self.on_content(candidate, content).await?;
                let finish = native_finish_reason(candidate);
                // A Gemini encoder gets the terminal frame's remaining Parts from ResponseDone.
                if finish.is_some()
                    && !frame_parts.is_empty()
                    && let Some(
                        UrpStreamEvent::NodeStart { extra_body, .. }
                        | UrpStreamEvent::NodeDelta { extra_body, .. }
                        | UrpStreamEvent::NodeDone { extra_body, .. },
                    ) = self.events.get_mut(start)
                {
                    extra_body.insert(GEMINI_FRAME_KEY.into(), json!("terminal"));
                } else if finish.is_none()
                    && !frame_parts.is_empty()
                    && (obj.contains_key("usageMetadata")
                        || candidate.contains_key("continuationToken")
                        || candidate.contains_key("finishReason"))
                    && let Some(
                        UrpStreamEvent::NodeDelta {
                            usage, extra_body, ..
                        }
                        | UrpStreamEvent::NodeDone {
                            usage, extra_body, ..
                        },
                    ) = self.events[start..].last_mut()
                {
                    // A checkpoint belongs to this increment, not to a future stop.
                    if obj.contains_key("usageMetadata") {
                        usage.clone_from(&self.usage);
                    }
                    let mut progress = Map::new();
                    for key in ["continuationToken", "finishReason"] {
                        if let Some(value) = candidate.get(key) {
                            progress.insert(key.into(), value.clone());
                        }
                    }
                    extra_body.insert(GEMINI_FRAME_KEY.into(), Value::Object(progress));
                }
            }
            if let Some(reason) = prompt_block_reason(&frame) {
                preserve_empty_candidates(obj, &mut self.extra_body);
                // `ResponseStart` can precede the block, so the node start reports it as well.
                let feedback = frame["promptFeedback"].clone();
                self.push_synthesized_node(
                    prompt_refusal(reason),
                    HashMap::from([("promptFeedback".to_string(), feedback)]),
                );
                self.finish_reason = Some(FinishReason::ContentFilter);
            }
            if self.finish_reason.is_none() {
                self.finish_reason = candidate.and_then(native_finish_reason);
            }
        }
        // Metadata after the finish reason still updates the terminal snapshot (GEM-10).
        if let Some(candidate) = candidate {
            self.candidate
                .ingest(candidate, &frame_parts, &self.output, &mut self.extra_body);
            self.candidate.attach_citations(&mut self.output, false);
        }
        if control_frame {
            self.emit_provider_control(frame);
        }
        Ok(())
    }

    fn emit_provider_control(&mut self, mut frame: Value) {
        let payload = frame.as_object_mut().unwrap();
        payload.retain(|key, _| {
            !matches!(
                key.as_str(),
                "usageMetadata" | "responseId" | "modelVersion" | "promptFeedback"
            ) && !is_internal_key(key)
        });
        if !payload.is_empty() {
            self.events.push(UrpStreamEvent::ProviderControl {
                protocol: "gemini".into(),
                event_name: "frame".into(),
                data: frame,
                extra_body: HashMap::new(),
            });
        }
    }

    fn start_response(&mut self, obj: &Map<String, Value>) {
        if let Some(id) = obj.get("responseId").and_then(Value::as_str) {
            self.response_id = id.to_string();
        }
        self.response_started = true;
        self.events.push(UrpStreamEvent::ResponseStart {
            usage: self.usage.clone(),
            id: self.response_id.clone(),
            model: obj
                .get("modelVersion")
                .and_then(Value::as_str)
                .unwrap_or(&self.request_model)
                .to_string(),
            // GenerateContentResponse carries no creation time.
            created_at: None,
            extra_body: self.extra_body.clone(),
        });
    }

    fn select_candidate<'v>(&mut self, frame: &'v Value) -> Option<&'v Map<String, Value>> {
        let index_of = |candidate: &Map<String, Value>| {
            candidate.get("index").and_then(Value::as_u64).unwrap_or(0)
        };
        match self.candidate_index {
            Some(selected) => frame
                .get("candidates")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_object)
                .find(|candidate| index_of(candidate) == selected),
            None => {
                let candidate = selected_candidate(frame)?;
                self.candidate_index = Some(index_of(candidate));
                Some(candidate)
            }
        }
    }

    /// Decodes the Parts of one frame and returns where each native Part landed in the output.
    async fn on_content(
        &mut self,
        candidate: &Map<String, Value>,
        content: &Map<String, Value>,
    ) -> AppResult<FrameParts> {
        let mut frame_parts = FrameParts::new();
        let Some(parts) = content.get("parts").map(content_parts) else {
            return Ok(frame_parts);
        };
        let content_extra = split_extra(content, &["role", "parts"]);
        let mut content_extra =
            (!content_extra.is_empty()).then(|| Value::Object(content_extra.into_iter().collect()));
        let frame_scores = frame_text_scores(candidate, parts);
        for (part_index, part) in parts.iter().enumerate() {
            if let Some(node_index) = self.on_call_fragment(part, &mut content_extra)? {
                frame_parts.insert(part_index, (node_index, 0));
                continue;
            }
            let mut node = decode_part(part, OrdinaryRole::Assistant).map_err(decode_error)?;
            restore_custom_bridge_call(&mut node, &self.custom_tool_names);
            if let Some(scores) = frame_scores.get(&part_index)
                && let Node::Text { logprobs, .. } = &mut node
                && self.scores_aligned()
            {
                *logprobs = Some(scores.clone());
            }
            if let Some(extra) = content_extra.take() {
                node.extra_body_mut()
                    .insert(GEMINI_CONTENT_EXTRA_KEY.into(), extra);
            }
            // Only the first Part of a frame can continue the previous frame's fragment.
            if part_index == 0
                && let Some((node_index, prefix)) = self.append_to_open(&mut node)
            {
                frame_parts.insert(part_index, (node_index, prefix));
                if let Some(delta) = initial_delta(&node) {
                    self.push_content_delta(node_index, delta, HashMap::new())
                        .await;
                }
                continue;
            }
            let appendable = is_appendable(&node);
            let text_offset = text_bytes(&self.output);
            let projected = project_response_node(node, text_offset);
            let bound = projected.len() > 1;
            for (position, node) in projected.into_iter().enumerate() {
                let stays_open = appendable && is_appendable(&node);
                // A signed thought is one complete Part. Only its `NodeDone` carries it, so an
                // encoder cannot emit the text before the signature.
                let signed_thought = !is_signature_carrier(&node)
                    && matches!(
                        node,
                        Node::Reasoning {
                            encrypted: Some(_),
                            ..
                        }
                    );
                let delta = initial_delta(&node).filter(|_| !signed_thought);
                let extra_body = node_extra(&node).clone();
                let mut start_extra = extra_body.clone();
                if bound && position == 0 {
                    start_extra.insert(GEMINI_FRAME_KEY.into(), json!("bound"));
                }
                let node_index = self.start_node(node, start_extra);
                if let Some(delta) = delta {
                    self.push_content_delta(node_index, delta, extra_body).await;
                }
                if stays_open {
                    self.open = Some(node_index);
                } else {
                    self.close_node(node_index);
                }
                if position == 0 {
                    frame_parts.insert(part_index, (node_index, 0));
                }
            }
        }
        Ok(frame_parts)
    }

    /// Streams a call that Vertex splits across `functionCall` Parts: the first one names the
    /// call, later ones carry only arguments, and the last one omits `willContinue`. Returns the
    /// node index of the call, or `None` for any other Part.
    fn on_call_fragment(
        &mut self,
        part: &Value,
        content_extra: &mut Option<Value>,
    ) -> AppResult<Option<usize>> {
        let Some(call) = part.get("functionCall") else {
            return Ok(None);
        };
        let partial_args = call.get("partialArgs").and_then(Value::as_array);
        let continues =
            will_continue(call) || partial_args.into_iter().flatten().any(will_continue);
        if let Some(name) = call
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
        {
            // Vertex can start the next call without a last fragment of this one.
            self.finish_call()?;
            if partial_args.is_none() && !continues {
                return Ok(None);
            }
            let custom = self.custom_tool_names.contains(name);
            let mut node = decode_part(part, OrdinaryRole::Assistant).map_err(decode_error)?;
            if let Node::ToolCall {
                arguments,
                tool_type,
                ..
            } = &mut node
            {
                arguments.clear();
                if custom {
                    *tool_type = ToolCallType::Custom;
                }
            }
            if let Some(extra) = content_extra.take() {
                node.extra_body_mut()
                    .insert(GEMINI_CONTENT_EXTRA_KEY.into(), extra);
            }
            let extra_body = node_extra(&node).clone();
            let node_index = self.start_node(node, extra_body);
            self.partial_call = Some((node_index, PartialArgs::new(custom)));
        }
        let Some((node_index, args)) = &mut self.partial_call else {
            return Ok(None);
        };
        let node_index = *node_index;
        let text = args
            .push(partial_args.map(Vec::as_slice).unwrap_or_default())
            .map_err(decode_error)?;
        self.push_arguments(node_index, text);
        if let Some(value) = part.get("thoughtSignature")
            && let Node::ToolCall { signature, .. } = &mut self.output[node_index]
        {
            *signature = Some(value.clone());
        }
        if !continues {
            self.finish_call()?;
        }
        Ok(Some(node_index))
    }

    fn push_arguments(&mut self, node_index: usize, text: String) {
        if text.is_empty() {
            return;
        }
        if let Node::ToolCall { arguments, .. } = &mut self.output[node_index] {
            arguments.push_str(&text);
        }
        let delta = NodeDelta::ToolCallArguments { arguments: text };
        self.events
            .push(node_delta(node_index, delta, HashMap::new()));
    }

    /// Completes the call whose arguments are still streaming, if any.
    fn finish_call(&mut self) -> AppResult<()> {
        if let Some((node_index, args)) = self.partial_call.take() {
            let text = args.finish().map_err(decode_error)?;
            self.push_arguments(node_index, text);
            self.close_node(node_index);
        }
        Ok(())
    }

    /// Frame scores attach only while every earlier non-empty Text node still holds valid scores,
    /// so one score sequence never spans unscored text.
    fn scores_aligned(&self) -> bool {
        self.output.iter().all(|node| match node {
            Node::Text {
                content, logprobs, ..
            } => content.is_empty() || crate::urp::logprobs::valid(logprobs, content).is_some(),
            _ => true,
        })
    }

    /// PG5b: appends `fragment` to the open node when nothing followed it and both are mergeable
    /// fragments. Returns the node index and the text bytes the node held before the fragment.
    fn append_to_open(&mut self, fragment: &mut Node) -> Option<(usize, u64)> {
        let index = self.open.filter(|index| index + 1 == self.output.len())?;
        let open = &mut self.output[index];
        let prefix = match open {
            Node::Text { content, .. } => content.len() as u64,
            _ => 0,
        };
        append_fragment(open, fragment).then_some((index, prefix))
    }

    /// PG5b1: announces a node, which completes the open node. An open Text node stays open for a
    /// following signature carrier, so late citations can still reach it.
    fn start_node(&mut self, node: Node, extra_body: HashMap<String, Value>) -> usize {
        if let Some(open) = self.open
            && !(is_signature_carrier(&node) && matches!(self.output[open], Node::Text { .. }))
        {
            self.close_node(open);
        }
        let node_index = self.output.len();
        self.events.push(UrpStreamEvent::NodeStart {
            node_index: node_index as u32,
            header: node_header(&node),
            extra_body,
        });
        self.output.push(node);
        node_index
    }

    fn close_node(&mut self, node_index: usize) {
        if self.open == Some(node_index) {
            self.open = None;
        }
        let node = self.output[node_index].clone();
        self.events.push(UrpStreamEvent::NodeDone {
            node_index: node_index as u32,
            extra_body: node_extra(&node).clone(),
            node,
            usage: None,
        });
    }

    /// Queues a complete node without native content (prompt refusal, continuation carrier).
    fn push_synthesized_node(&mut self, node: Node, start_extra: HashMap<String, Value>) {
        let delta = initial_delta(&node);
        let node_index = self.start_node(node, start_extra);
        self.events
            .extend(delta.map(|delta| node_delta(node_index, delta, HashMap::new())));
        self.close_node(node_index);
    }

    /// Emits the terminal snapshot. Without a finish reason or prompt block the stream fails
    /// with `upstream_stream_missing_terminal` (PG5d).
    pub(super) async fn finish(&mut self) -> AppResult<()> {
        self.flush_visible_output_bytes().await;
        let Some(mut finish_reason) = self.finish_reason else {
            return Err(AppError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_stream_missing_terminal",
                "Gemini stream ended without a finishReason or prompt block",
            ));
        };
        // Vertex can finish without a last fragment of the current call.
        self.finish_call()?;
        if finish_reason == FinishReason::Stop
            && self
                .output
                .iter()
                .any(|node| matches!(node, Node::ToolCall { .. }))
        {
            finish_reason = FinishReason::ToolCalls;
        }
        self.candidate.attach_citations(&mut self.output, true);
        self.candidate.finish_grounding(&mut self.extra_body);
        self.attach_scores();
        if let Some(open) = self.open {
            self.close_node(open);
        }

        let outcome = response_outcome(Some(self.candidate.metadata()), Some(finish_reason));
        if let Some(carrier) =
            continuation_token(self.candidate.metadata()).map(continuation_carrier)
        {
            self.push_synthesized_node(carrier, HashMap::new());
        }
        self.flush().await;
        let terminal_event = if outcome
            .as_ref()
            .is_some_and(|outcome| outcome.status == ResponseStatus::Failed)
        {
            "response.failed"
        } else {
            "response.completed"
        };
        let output = (0u32..)
            .zip(std::mem::take(&mut self.output))
            .map(|(index, node)| TerminalNode::streamed(index, node))
            .collect();
        let usage = self.usage.take();
        let extra_body = std::mem::take(&mut self.extra_body);
        let _ = self
            .tx
            .send(UrpStreamEvent::ResponseDone {
                outcome,
                finish_reason: Some(finish_reason),
                usage,
                output,
                extra_body,
            })
            .await;
        record_stream_terminal_event(&self.runtime_metrics, terminal_event, None).await;
        Ok(())
    }

    /// GEM-8: applies the accumulated token scores. Scores that the open Text node did not stream
    /// yet reach it as an empty-text delta; completed nodes receive them only through
    /// `ResponseDone.output`.
    fn attach_scores(&mut self) {
        let streamed = match self.open.map(|open| &self.output[open]) {
            Some(Node::Text { logprobs, .. }) => logprobs.clone().unwrap_or_default(),
            _ => Vec::new(),
        };
        self.candidate.attach_logprobs(&mut self.output);
        if let Some(open) = self.open
            && let Node::Text {
                logprobs: Some(scores),
                ..
            } = &self.output[open]
            && let Some(late) = scores.strip_prefix(streamed.as_slice())
            && !late.is_empty()
        {
            let delta = NodeDelta::Text {
                content: String::new(),
                signature: None,
                citations: Vec::new(),
                logprobs: Some(late.to_vec()),
            };
            self.events.push(node_delta(open, delta, HashMap::new()));
        }
    }

    /// Emits the URP error of a native error object and returns the stream failure.
    async fn native_error(&mut self, error: &Value) -> AppError {
        let code = error
            .get("status")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| {
                error
                    .get("code")
                    .filter(|value| !value.is_null())
                    .map(|value| {
                        value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.to_string())
                    })
            })
            .unwrap_or_else(|| "upstream_error".into());
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| error.to_string());
        let extra_body = error
            .as_object()
            .map(|error| split_extra(error, &["code", "message", "status"]))
            .unwrap_or_default();
        let native_status = error
            .get("code")
            .and_then(Value::as_u64)
            .filter(|status| (400..=599).contains(status))
            .map(|status| status as u16);
        let sent = self
            .tx
            .send(UrpStreamEvent::Error {
                code: Some(code.clone()),
                message: message.clone(),
                detail: Box::new(StreamErrorDetail {
                    status: native_status,
                    ..Default::default()
                }),
                extra_body,
            })
            .await
            .is_ok();
        record_stream_upstream_terminal_error(
            &self.runtime_metrics,
            "error",
            StreamTerminalError {
                code: code.clone(),
                message: message.clone(),
                http_status: native_status.unwrap_or(StatusCode::BAD_GATEWAY.as_u16()),
                error_type: error
                    .get("status")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                param: None,
            },
            error.get("code").and_then(Value::as_str),
            error.get("type").and_then(Value::as_str),
            crate::upstream::UpstreamErrorFields::from_json(error),
        )
        .await;
        AppError::new(StatusCode::BAD_GATEWAY, code, message)
            .with_downstream_stream_terminal_sent(sent)
    }
}
