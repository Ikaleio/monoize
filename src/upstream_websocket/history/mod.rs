mod calls;
mod snapshot;
use calls::canonical_call_value;
pub(crate) use calls::{output_calls, pre_strip_orphaned_calls};
use snapshot::*;
pub(super) use snapshot::{Digest, digest, reserve, save_ws_snapshot_raw};
pub(crate) use snapshot::{save_ws_snapshot, set_ws_snapshot_reclaimer};

use super::*;
use ring::digest::Context as Sha;
use std::io::{self, Write};

const COMPACT_INPUT_MAX_BYTES: usize = 128 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Mark {
    pub len: usize,
    hash: Digest,
}

/// Writes already sorted entries as one delimited JSON object, so a nested
/// entry can never hash like an adjacent top-level field.
fn write_sorted_entries<'a>(
    out: &mut impl Write,
    entries: impl IntoIterator<Item = (&'a String, &'a Value)>,
    payload: Option<&crate::payload::Payload>,
) -> io::Result<()> {
    out.write_all(b"{")?;
    for (index, (key, value)) in entries.into_iter().enumerate() {
        if index != 0 {
            out.write_all(b",")?;
        }
        serde_json::to_writer(&mut *out, key)?;
        out.write_all(b":")?;
        crate::payload::write_json_sorted(out, value, payload)?;
    }
    out.write_all(b"}")
}

/// Digest of `value` that ignores object key insertion order.
pub(in crate::upstream_websocket) fn sorted_value_digest(value: &Value) -> Digest {
    sorted_digest(|sink| crate::payload::write_json_sorted(sink, value, None))
}

/// Digest of object `entries` (already in key order) that ignores nested key order.
pub(in crate::upstream_websocket) fn sorted_entries_digest<'a>(
    entries: impl IntoIterator<Item = (&'a String, &'a Value)>,
) -> Digest {
    sorted_digest(|sink| write_sorted_entries(sink, entries, None))
}

#[derive(Clone)]
pub(super) struct Basis {
    pub input: Mark,
    /// Controls an explicit parent depends on.
    compatibility: Digest,
    /// Every control except delivery options; automatic reuse needs all equal.
    strict: Digest,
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
    strict: Digest,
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

/// Delivery options of one response never select the context of its parent.
fn is_delivery_field(key: &str) -> bool {
    matches!(key, "previous_response_id" | "stream" | "stream_options")
}

/// A Standard parent carries none of these controls forward: the caller
/// sends instructions, tools and settings again on every turn, so an
/// explicit continuation can change them.
fn is_standard_turn_control(key: &str) -> bool {
    matches!(
        key,
        "instructions"
            | "tools"
            | "tool_choice"
            | "parallel_tool_calls"
            | "max_tool_calls"
            | "reasoning"
            | "text"
            | "include"
            | "store"
            | "service_tier"
            | "prompt_cache_key"
            | "prompt_cache_retention"
            | "prompt_cache_options"
            | "temperature"
            | "top_p"
            | "top_logprobs"
            | "max_output_tokens"
            | "truncation"
            | "metadata"
            | "safety_identifier"
            | "user"
    )
}

/// Hashes every control into `strict` and the controls an explicit parent
/// depends on into `compatibility`. Returns the compact bytes of all fields
/// except the `input` value.
fn measure_and_hash_object_fields(
    object: &serde_json::Map<String, Value>,
    dialect: ResponsesDialect,
    active_payload: Option<&crate::payload::Payload>,
    compatibility: &mut io::BufWriter<Sink>,
    strict: &mut io::BufWriter<Sink>,
) -> usize {
    let mut non_input_bytes = 0usize;
    // Encoders can insert extension fields in `HashMap` order, so the
    // compatibility digest visits fields by key instead of insertion order.
    let mut entries: Vec<_> = object.iter().collect();
    entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
    for (key, value) in entries {
        non_input_bytes = non_input_bytes
            .saturating_add(crate::upstream::counted_json_len(key).expect("JSON key") + 2);
        if key == "input" {
            continue;
        }
        non_input_bytes =
            non_input_bytes.saturating_add(crate::upstream::serialized_json_len(value));
        if is_delivery_field(key) {
            continue;
        }
        let write = |out: &mut io::BufWriter<Sink>| -> io::Result<()> {
            if key == "client_metadata" && value.is_object() {
                let Some(stable) = stable_client_metadata(value) else {
                    return Ok(());
                };
                serde_json::to_writer(&mut *out, key)?;
                return write_sorted_entries(out, stable, None);
            }
            serde_json::to_writer(&mut *out, key)?;
            crate::payload::write_json_sorted(out, value, active_payload)
        };
        write(strict).expect("digest field");
        if !(dialect == ResponsesDialect::Standard && is_standard_turn_control(key)) {
            write(compatibility).expect("digest field");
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
        let mut hash = Digest::default();
        prefixes.push(hash);
        // Keep a small compact input for direct reuse as the wire frame. It
        // keeps the client's key order; only the digest sorts object keys.
        // Larger histories still stream through the hash with bounded memory.
        let mut compact_input = active_payload.is_none().then(|| {
            let mut compact = Vec::with_capacity(2048);
            compact.extend_from_slice(br#"{"input":["#);
            compact
        });
        let mut input_bytes = 0usize;
        for (index, item) in items.iter().enumerate() {
            let (next_hash, item_bytes) =
                extend_with_payload(&mut writer, hash, item, active_payload);
            hash = next_hash;
            input_bytes = input_bytes.saturating_add(item_bytes);
            prefixes.push(hash);
            if let Some(input) = &mut compact_input {
                if input.len().saturating_add(item_bytes) < COMPACT_INPUT_MAX_BYTES {
                    if index != 0 {
                        input.push(b',');
                    }
                    serde_json::to_writer(&mut *input, item).expect("JSON item");
                } else {
                    compact_input = None;
                }
            }
        }
        // Measure every field. An explicit parent binds only to stateful
        // controls and unknown extensions; automatic reuse binds to all.
        let mut strict = io::BufWriter::with_capacity(1024, Sink::new());
        if let Some(metadata) = metadata {
            writer.write_all(&metadata).expect("metadata hash");
            strict.write_all(&metadata).expect("metadata hash");
        }
        let object = body.as_object().expect("object with input");
        // Exact compact JSON length without rescanning `input` (and its spools):
        // `{` + `[` + `]` = 3 bytes, commas between input items = len-1,
        // and each key contributes `counted_json_len(key) + 2` (`:` and `,`/`}`).
        let non_input_bytes = measure_and_hash_object_fields(
            object,
            dialect,
            active_payload,
            &mut writer,
            &mut strict,
        );
        let size = input_bytes
            .saturating_add(items.len().saturating_sub(1))
            .saturating_add(3)
            .saturating_add(non_input_bytes);
        writer.flush().unwrap();
        strict.flush().unwrap();
        let basis = Basis {
            input: Mark {
                len: items.len(),
                hash,
            },
            compatibility: writer.get_mut().finish(),
            strict: strict.get_mut().finish(),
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

    fn compatible(&self, signature: Digest) -> bool {
        !self.reset && self.basis.compatibility == signature
    }

    pub(super) fn continues(&self, checkpoint: &Basis) -> bool {
        self.contains(checkpoint.input) && self.compatible(checkpoint.compatibility)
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
        self.compatible(tip.compatibility).then_some(matched)
    }

    /// Matches a full resend of the parent turn's history. An input that
    /// equals the parent history exactly yields an empty suffix that still
    /// continues from the parent response. Like Codex, every control except
    /// delivery options must equal the parent's.
    pub(super) fn tail(&self, tip: &Tip) -> Option<usize> {
        if self.reset
            || self.basis.strict != tip.strict
            || tip.complete.len == 0
            || self.basis.input.len < tip.complete.len
            || !(self.contains(tip.complete)
                || self.contains(tip.echo)
                || self.contains(tip.compact))
        {
            return None;
        }
        Some(tip.complete.len)
    }

    /// Matches a full resend of a response the upstream stored. The upstream
    /// carries no per-turn control forward, so only the parent's stateful
    /// controls must match.
    pub(super) fn stored(&self, tip: &Tip) -> Option<usize> {
        (tip.complete.len != 0
            && self.compatible(tip.compatibility)
            && (self.contains(tip.complete)
                || self.contains(tip.echo)
                || self.contains(tip.compact)))
        .then_some(tip.complete.len)
    }
}

struct WithoutCallsTracker {
    mark: Mark,
    sink: Option<CallSink>,
    count: usize,
    valid: bool,
}

impl WithoutCallsTracker {
    fn new(input: Mark, prev: Option<(Sha, Mark)>, http: bool) -> Self {
        let (mark, sink, count) = if !http && let Some((prev_sha, prev_mark)) = prev {
            (prev_mark, Some(CallSink::resume(prev_sha)), 1usize)
        } else {
            (input, (!http).then(CallSink::new), 0usize)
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
                && crate::payload::write_json_sorted(sink, &canonical, active_payload).is_ok()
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
        self.sink
            .map(|sink| (sink.state(), sink.finish(), self.mark))
    }
}

/// Mirrors how the Responses encoder re-encodes an echoed output item: it
/// always writes `annotations`, but keeps native `logprobs` absent when the
/// upstream omitted them.
fn normalize_output_message_item(item: &mut Value) -> Option<()> {
    crate::urp::encode::openai_responses::sanitize_request_input_item(item);
    if item.get("type").and_then(Value::as_str) == Some("message") {
        let content = item.get_mut("content")?.as_array_mut()?;
        for part in content {
            if part.get("type").and_then(Value::as_str) == Some("output_text") {
                part.as_object_mut()?
                    .entry("annotations")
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
            strict: self.strict,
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
            strict: self.strict,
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
