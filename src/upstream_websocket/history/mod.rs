mod calls;
mod snapshot;
use calls::canonical_call_value;
pub(crate) use calls::{output_calls, pre_strip_orphaned_calls};
pub(crate) use snapshot::save_ws_snapshot;
use snapshot::*;
pub(super) use snapshot::{Digest, digest, reserve, save_ws_snapshot_raw};

use super::*;
use ring::digest::Context as Sha;
use std::io::{self, Write};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Mark {
    pub len: usize,
    hash: Digest,
}

// A new function can extend an existing catalog. A removed or redefined
// function cannot: its old declaration is part of the upstream history.
struct Tools {
    members: Vec<Digest>,
    _memory: ByteCharge,
}

impl Tools {
    fn collect(body: &Value) -> Option<Arc<Self>> {
        let mut members = Vec::new();
        let mut names = HashSet::new();
        for item in body
            .get("tools")
            .map_or(Some(&[][..]), |v| v.as_array().map(Vec::as_slice))?
        {
            let (namespace, tools) = if item["type"] == "namespace" {
                let header: std::collections::BTreeMap<_, _> = item
                    .as_object()?
                    .iter()
                    .filter(|(key, _)| key.as_str() != "tools")
                    .collect();
                members.push(digest(&header));
                (item["name"].as_str()?, item["tools"].as_array()?.as_slice())
            } else {
                ("functions", std::slice::from_ref(item))
            };
            for tool in tools {
                if matches!(tool["type"].as_str(), Some("function" | "custom")) {
                    if !names.insert((namespace, tool["name"].as_str()?)) {
                        return None;
                    }
                    members.push(digest(&(namespace, tool)));
                } else {
                    return None;
                }
            }
        }
        members.sort_unstable();
        let memory = reserve(members.capacity() * size_of::<Digest>())?;
        Some(Arc::new(Self {
            members,
            _memory: memory,
        }))
    }
}

#[derive(Clone)]
pub(super) struct Basis {
    pub input: Mark,
    compatibility: Digest,
    tools: Option<Arc<Tools>>,
    /// Carried forward across turns when earlier unanswered calls were stripped
    /// by the stateless encoder so Turn 2+ continuations still match upstream.
    without_calls: Option<(Sha, Mark)>,
}

pub(super) type ProjectedBase = (Mark, Sha, Mark);

/// Result of an explicit continuation match. When `projected_base` is `Some`,
/// the match relied on `Tip::without_calls` (orphan stripping), so the next
/// turn's `Basis` must extend both `complete` (the real complete upstream
/// history including unanswered calls) and `without_calls` (the stripped
/// projection, so subsequent turns also continue on the same socket).
#[derive(Clone)]
pub(super) struct ExplicitMatch {
    pub offset: usize,
    pub projected_base: Option<ProjectedBase>,
}

/// Hash the input exactly, with separate marks for supported output echoes.
/// The client can omit response bookkeeping but cannot substitute other IDs.
#[derive(Clone)]
pub(super) struct Tip {
    compatibility: Digest,
    tools: Option<Arc<Tools>>,
    complete: Mark,
    echo: Mark,
    compact: Mark,
    without_calls: Option<(Sha, Digest, Mark)>,
}

pub(crate) struct History {
    pub(super) basis: Basis,
    reset: bool,
    parent_calls: Option<(Digest, usize)>,
    prefixes: Vec<Digest>,
    pub(super) compact_size: usize,
    pub(super) compact_input: Option<Vec<u8>>,
    _memory: ByteCharge,
}

fn is_per_turn_field(key: &str, dialect: ResponsesDialect, tools_tracked: bool) -> bool {
    key == "previous_response_id"
        || (key == "tools" && tools_tracked)
        || (dialect == ResponsesDialect::Standard
            && matches!(
                key,
                "tool_choice"
                    | "parallel_tool_calls"
                    | "service_tier"
                    | "prompt_cache_key"
                    | "prompt_cache_retention"
                    | "temperature"
                    | "top_p"
                    | "max_output_tokens"
                    | "metadata"
            ))
}

fn measure_and_hash_object_fields(
    object: &serde_json::Map<String, Value>,
    dialect: ResponsesDialect,
    tools_tracked: bool,
    active_payload: Option<&crate::payload::Payload>,
    writer: &mut io::BufWriter<Sink>,
) -> usize {
    let mut non_input_bytes = 0usize;
    for (key, value) in object {
        non_input_bytes = non_input_bytes
            .saturating_add(crate::upstream::counted_json_len(key).expect("JSON key") + 2);
        if key == "input" {
            continue;
        }
        non_input_bytes =
            non_input_bytes.saturating_add(crate::upstream::serialized_json_len(value));
        if key == "client_metadata" && value.is_object() {
            if let Some(stable) = stable_client_metadata(value) {
                serde_json::to_writer(&mut *writer, &(key, stable)).unwrap();
            }
            continue;
        }
        if is_per_turn_field(key, dialect, tools_tracked) {
            continue;
        }
        let ignored = match (dialect, key.as_str()) {
            (ResponsesDialect::Standard, "reasoning") => Some("effort"),
            (ResponsesDialect::Standard, "text") => Some("verbosity"),
            _ => None,
        };
        if let (Some(ignored), Some(fields)) = (ignored, value.as_object()) {
            if fields.keys().all(|k| k == ignored) {
                continue;
            }
            let state: std::collections::BTreeMap<_, _> = fields
                .iter()
                .filter(|(k, _)| k.as_str() != ignored)
                .collect();
            serde_json::to_writer(&mut *writer, key).unwrap();
            for (k, v) in state {
                serde_json::to_writer(&mut *writer, k).unwrap();
                crate::payload::write_json(&mut *writer, v, active_payload).unwrap();
            }
        } else {
            serde_json::to_writer(&mut *writer, key).unwrap();
            crate::payload::write_json(&mut *writer, value, active_payload).unwrap();
        }
    }
    non_input_bytes
}

impl History {
    /// Computes the original compact JSON size and the history index together.
    pub(crate) fn measure(
        body: &Value,
        dialect: ResponsesDialect,
        metadata: Option<Digest>,
    ) -> (usize, Option<Self>) {
        let Some(items) = body.get("input").and_then(Value::as_array).filter(|a| {
            a.len() <= crate::runtime_settings::current().responses_ws_history_max_items
        }) else {
            return (crate::upstream::serialized_json_len(body), None);
        };
        let Some(memory) = reserve((items.len() + 1) * size_of::<Digest>()) else {
            metrics::counter!("monoize_responses_prefix_budget_miss_total").increment(1);
            return (crate::upstream::serialized_json_len(body), None);
        };
        let started = std::time::Instant::now();
        let payload = crate::payload::current();
        let active_payload = payload.as_deref().filter(|p| !p.is_empty());
        let mut writer = io::BufWriter::with_capacity(4096, Sink::new());
        let mut prefixes = Vec::with_capacity(items.len() + 1);
        let mut hash = [0; 32];
        prefixes.push(hash);
        if active_payload.is_none() {
            let mut compact = Vec::with_capacity(2048);
            compact.extend_from_slice(br#"{"input":["#);
            writer.get_mut().compact = Some(compact);
        }
        let mut input_bytes = 0usize;
        for (index, item) in items.iter().enumerate() {
            if index != 0
                && let Some(input) = &mut writer.get_mut().compact
            {
                input.push(b',');
            }
            let (next_hash, item_bytes) =
                extend_with_payload(&mut writer, hash, item, active_payload);
            hash = next_hash;
            input_bytes = input_bytes.saturating_add(item_bytes);
            prefixes.push(hash);
        }
        // Measure every field, but only bind automatic reuse to stateful
        // controls and unknown extensions. Turn settings are sent again.
        let compact_input = writer.get_mut().compact.take();
        if let Some(metadata) = metadata {
            writer.write_all(&metadata).expect("metadata hash");
        }
        let object = body.as_object().expect("object with input");
        let tools = if dialect == ResponsesDialect::Standard {
            Tools::collect(body)
        } else {
            None
        };
        // Exact compact JSON length without rescanning `input` (and its spools):
        // `{` + `[` + `]` = 3 bytes, commas between input items = len-1,
        // and each key contributes `counted_json_len(key) + 2` (`:` and `,`/`}`).
        let non_input_bytes = measure_and_hash_object_fields(
            object,
            dialect,
            tools.is_some(),
            active_payload,
            &mut writer,
        );
        let size = input_bytes
            .saturating_add(items.len().saturating_sub(1))
            .saturating_add(3)
            .saturating_add(non_input_bytes);
        writer.flush().unwrap();
        let basis = Basis {
            input: Mark {
                len: items.len(),
                hash,
            },
            compatibility: writer.get_mut().finish(),
            tools,
            without_calls: None,
        };
        metrics::histogram!("monoize_responses_prefix_seconds")
            .record(started.elapsed().as_secs_f64());
        (
            size,
            Some(Self {
                basis,
                reset: body.get("previous_response_id") == Some(&Value::Null),
                parent_calls: None,
                prefixes,
                compact_size: size,
                compact_input,
                _memory: memory,
            }),
        )
    }

    pub(super) fn contains(&self, mark: Mark) -> bool {
        self.prefixes.get(mark.len) == Some(&mark.hash)
    }

    fn compatible(&self, signature: Digest, tools: Option<&Tools>) -> bool {
        if self.reset || self.basis.compatibility != signature {
            return false;
        }
        match (tools, self.basis.tools.as_deref()) {
            (None, None) => true,
            (Some(old), Some(new)) => old
                .members
                .iter()
                .all(|d| new.members.binary_search(d).is_ok()),
            _ => false,
        }
    }

    pub(super) fn continues(&self, checkpoint: &Basis) -> bool {
        self.contains(checkpoint.input)
            && self.compatible(checkpoint.compatibility, checkpoint.tools.as_deref())
    }

    pub(super) fn bind_parent_calls(&mut self, calls: Digest, body: &Value) {
        let Some(items) = body.get("input").and_then(Value::as_array) else {
            return;
        };
        // Never project through a tool result, a replacement call or any
        // other stateful input. Those require an exact full prefix match.
        let suffix = items
            .iter()
            .rev()
            .take_while(|item| {
                item.get("role").and_then(Value::as_str) == Some("user")
                    && item.get("type").is_none_or(|kind| kind == "message")
            })
            .count();
        if suffix != 0 {
            self.parent_calls = Some((calls, items.len() - suffix));
        }
    }

    pub(super) fn explicit(&self, tip: &Tip) -> Option<ExplicitMatch> {
        let matched = if self.contains(tip.complete) {
            ExplicitMatch {
                offset: tip.complete.len,
                projected_base: None,
            }
        } else {
            let (sha, expected, projected) = tip.without_calls.as_ref()?;
            let (actual, first_user) = self.parent_calls?;
            if *expected != actual || projected.len < first_user || !self.contains(*projected) {
                return None;
            }
            ExplicitMatch {
                offset: projected.len,
                projected_base: Some((tip.complete, sha.clone(), *projected)),
            }
        };
        self.compatible(tip.compatibility, tip.tools.as_deref())
            .then_some(matched)
    }

    pub(super) fn tail(&self, tip: &Tip) -> Option<usize> {
        if tip.complete.len == 0
            || self.basis.input.len <= tip.complete.len
            || !(self.contains(tip.complete)
                || self.contains(tip.echo)
                || self.contains(tip.compact))
        {
            return None;
        }
        self.compatible(tip.compatibility, tip.tools.as_deref())
            .then_some(tip.complete.len)
    }
}

struct WithoutCallsTracker {
    mark: Mark,
    sink: Option<Sink>,
    count: usize,
    valid: bool,
}

impl WithoutCallsTracker {
    fn new(input: Mark, prev: Option<(Sha, Mark)>, http: bool) -> Self {
        let (mark, sink, count) = if !http && let Some((prev_sha, prev_mark)) = prev {
            (
                prev_mark,
                Some(Sink {
                    hash: prev_sha,
                    bytes: 0,
                    compact: None,
                }),
                1usize,
            )
        } else {
            (input, (!http).then(Sink::new), 0usize)
        };
        Self {
            mark,
            sink,
            count,
            valid: !http,
        }
    }

    fn record_item(
        &mut self,
        kind: &str,
        item: &Value,
        before: Mark,
        complete: Mark,
        complete_item_hash: Digest,
        active_payload: Option<&crate::payload::Payload>,
    ) {
        if !self.valid {
            return;
        }
        if matches!(kind, "function_call" | "custom_tool_call") {
            if let Some(canonical) = canonical_call_value(item)
                && let Some(sink) = self.sink.as_mut()
                && serde_json::to_writer(&mut *sink, &self.mark.len).is_ok()
                && crate::payload::write_json(sink, &canonical, active_payload).is_ok()
            {
                self.count += 1;
            } else {
                self.valid = false;
            }
        } else if self.mark == before {
            self.mark = complete;
        } else {
            self.mark.hash = combine_mark_hash(self.mark.hash, complete_item_hash);
            self.mark.len += 1;
        }
    }

    fn finish(self) -> Option<(Sha, Digest, Mark)> {
        if !self.valid || self.count == 0 {
            return None;
        }
        self.sink.map(|sink| {
            let sha = sink.hash.clone();
            let digest = sink
                .hash
                .finish()
                .as_ref()
                .try_into()
                .expect("SHA-256 size");
            (sha, digest, self.mark)
        })
    }
}

fn normalize_output_message_item(item: &mut Value) -> Option<()> {
    crate::urp::encode::openai_responses::sanitize_request_input_item(item);
    if item.get("type").and_then(Value::as_str) == Some("message") {
        let content = item.get_mut("content")?.as_array_mut()?;
        for part in content {
            if part.get("type").and_then(Value::as_str) == Some("output_text") {
                let part = part.as_object_mut()?;
                part.entry("annotations")
                    .or_insert_with(|| Value::Array(Vec::new()));
                part.entry("logprobs")
                    .or_insert_with(|| Value::Array(Vec::new()));
            }
        }
    }
    Some(())
}

fn strip_removable_output_fields(item: &mut Value, removable: bool, reasoning: bool) -> Option<()> {
    if removable {
        let fields = item.as_object_mut()?;
        fields.remove("id");
        fields.remove("status");
        fields.remove("internal_chat_message_metadata_passthrough");
        if reasoning {
            if fields
                .get("content")
                .is_some_and(|v| v.is_null() || v.as_array().is_some_and(Vec::is_empty))
            {
                fields.remove("content");
            }
            remove_turn_metadata(fields);
        }
    }
    Some(())
}

impl Basis {
    /// Rebuilds the turn's `Basis` from the real complete upstream `base` mark
    /// plus the suffix of `input` items actually appended by this turn, while
    /// also advancing `without_calls` so subsequent turns with the same
    /// still-unanswered tool calls continue on the same socket.
    pub(super) fn extend_from_mark(
        &self,
        mut base: Mark,
        calls_sha: Sha,
        mut without_calls_mark: Mark,
        suffix: &[Value],
    ) -> Option<Self> {
        if base.len + suffix.len()
            > crate::runtime_settings::current().responses_ws_history_max_items
        {
            return None;
        }
        let payload = crate::payload::current();
        let active_payload = payload.as_deref().filter(|p| !p.is_empty());
        let mut writer = io::BufWriter::with_capacity(4096, Sink::new());
        for item in suffix {
            let (item_hash, _) = hash_item_with_payload(&mut writer, item, active_payload);
            base.hash = combine_mark_hash(base.hash, item_hash);
            base.len += 1;
            without_calls_mark.hash = combine_mark_hash(without_calls_mark.hash, item_hash);
            without_calls_mark.len += 1;
        }
        Some(Self {
            input: base,
            compatibility: self.compatibility,
            tools: self.tools.clone(),
            without_calls: Some((calls_sha, without_calls_mark)),
        })
    }

    pub(super) fn completed(self, items: &mut [Value], http: bool) -> Option<Tip> {
        if items.is_empty()
            || self.input.len + items.len()
                > crate::runtime_settings::current().responses_ws_history_max_items
        {
            return None;
        }
        let payload = crate::payload::current();
        let active_payload = payload.as_deref().filter(|p| !p.is_empty());
        let mut writer = io::BufWriter::with_capacity(4096, Sink::new());
        let mut complete = self.input;
        let mut echo = self.input;
        let mut compact = self.input;
        let mut without_calls = WithoutCallsTracker::new(self.input, self.without_calls, http);

        for item in items {
            normalize_output_message_item(item)?;
            let before = complete;
            let (complete_item_hash, _) = hash_item_with_payload(&mut writer, item, active_payload);
            complete.hash = combine_mark_hash(complete.hash, complete_item_hash);
            complete.len += 1;
            let kind = item.get("type").and_then(Value::as_str)?;
            let reasoning = kind == "reasoning" && item["encrypted_content"].is_string();
            let call =
                matches!(kind, "function_call" | "custom_tool_call") && item["call_id"].is_string();
            let removable = reasoning || call || (kind == "message" && item["role"] == "assistant");
            without_calls.record_item(
                kind,
                item,
                before,
                complete,
                complete_item_hash,
                active_payload,
            );
            strip_removable_output_fields(item, removable, reasoning)?;
            let prior_echo = echo;
            if !removable && echo == before {
                echo = complete;
            } else {
                echo.hash = extend_with_payload(&mut writer, echo.hash, item, active_payload).0;
                echo.len += 1;
            }
            let stripped = (call || item["role"] == "assistant")
                && remove_turn_metadata(item.as_object_mut()?);
            if !stripped && compact == prior_echo {
                compact = echo;
            } else {
                compact.hash =
                    extend_with_payload(&mut writer, compact.hash, item, active_payload).0;
                compact.len += 1;
            }
        }
        Some(Tip {
            compatibility: self.compatibility,
            tools: self.tools,
            complete,
            echo,
            compact,
            without_calls: without_calls.finish(),
        })
    }
}

fn remove_turn_metadata(fields: &mut serde_json::Map<String, Value>) -> bool {
    if fields
        .get("metadata")
        .and_then(Value::as_object)
        .is_some_and(|meta| meta.len() == 1 && meta.contains_key("turn_id"))
    {
        fields.remove("metadata");
        return true;
    }
    false
}
