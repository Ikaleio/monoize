mod calls;
mod canonical;
mod semantic;
mod snapshot;
use calls::canonical_call_value;
pub(crate) use calls::{output_calls, pre_strip_orphaned_calls};
pub(super) use semantic::InputPrefixes;
use semantic::{Marks, SemanticOutput, SemanticTip, ToolBatch};
pub(super) use semantic::{SendPlan, SessionBaseline};
use snapshot::*;
pub(super) use snapshot::{Digest, digest, reserve, reserve_ws_snapshot_bytes};
pub(crate) use snapshot::{
    publish_history_usage, save_ws_snapshot, save_ws_snapshot_raw, set_ws_snapshot_reclaimer,
};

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
    upstream_input: Option<Mark>,
    dialect: ResponsesDialect,
    marks: Marks,
    phases: Arc<[(usize, Digest)]>,
    cached_bytes: usize,
    pub baseline: Option<Arc<SessionBaseline>>,
    /// Controls an explicit parent depends on.
    compatibility: Digest,
    /// Every control except delivery options, including Codex session controls.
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

/// Explicit continuation uses the upstream transcript, automatic matching
/// also accepts the client's semantic projection.
#[derive(Clone)]
pub(super) struct Tip {
    compatibility: Digest,
    strict: Digest,
    pub complete: Mark,
    semantic: Arc<SemanticTip>,
    pub cached_bytes: usize,
    pub baseline: Option<Arc<SessionBaseline>>,
    without_calls: Option<(Sha, Digest, Mark)>,
}

pub(crate) struct History {
    pub(super) basis: Basis,
    reset: bool,
    parent_calls: Option<(Digest, usize)>,
    batch: Option<ToolBatch>,
    prefixes: InputPrefixes,
    cached: Option<CachedInputPrefix>,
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
    baseline: bool,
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
        if is_delivery_field(key) || ID_FIELDS.contains(&key.as_str()) {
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
        if baseline && key == "tools" {
            continue;
        }
        if baseline
            && key == "reasoning"
            && let Some(fields) = value.as_object()
        {
            serde_json::to_writer(&mut *compatibility, key).expect("reasoning key");
            let sorted: std::collections::BTreeMap<_, _> =
                fields.iter().filter(|(k, _)| *k != "effort").collect();
            write_sorted_entries(compatibility, sorted, active_payload)
                .expect("reasoning controls");
        } else if !(dialect == ResponsesDialect::Standard && is_standard_turn_control(key)) {
            write(compatibility).expect("digest field");
        }
    }
    non_input_bytes
}

fn measure_input_items(
    items: &[Value],
    payload: Option<&crate::payload::Payload>,
    cached: Option<&InputPrefixes>,
    writer: &mut io::BufWriter<Sink>,
) -> (InputPrefixes, Option<Vec<u8>>) {
    let skip = cached.map_or(0, InputPrefixes::len);
    let mut prefixes = InputPrefixes::suffix(cached, items.len() - skip);
    let mut compact_input = (cached.is_none() && payload.is_none()).then(|| {
        let mut input = Vec::with_capacity(2048);
        input.extend_from_slice(br#"{"input":["#);
        input
    });
    for (index, item) in items.iter().enumerate().skip(skip) {
        let bytes = prefixes.append(writer, item, index + 1, payload);
        if let Some(input) = &mut compact_input {
            if input.len().saturating_add(bytes) < COMPACT_INPUT_MAX_BYTES {
                if index != 0 {
                    input.push(b',');
                }
                serde_json::to_writer(&mut *input, item).expect("JSON item");
            } else {
                compact_input = None;
            }
        }
    }
    (prefixes, compact_input)
}

impl History {
    pub(super) fn extend_cached_input_hashes(prefixes: &mut InputPrefixes, items: &[Value]) {
        let mut writer = io::BufWriter::with_capacity(4096, Sink::new());
        for item in items {
            prefixes.append(&mut writer, item, prefixes.len() + 1, None);
        }
    }

    pub(crate) fn measure_with_cached_prefix(
        body: &Value,
        dialect: ResponsesDialect,
        metadata: Option<Digest>,
        cached_prefix: Option<&CachedInputPrefix>,
    ) -> (usize, Option<Self>) {
        let Some(items) = body.get("input").and_then(Value::as_array).filter(|a| {
            a.len() <= crate::runtime_settings::current().responses_ws_history_max_items
        }) else {
            return (crate::upstream::serialized_json_len(body), None);
        };
        let payload = crate::payload::current().filter(|p| !p.is_empty());
        let active_payload = payload.as_deref();
        let cached = cached_prefix
            .filter(|p| active_payload.is_none() && p.len() <= items.len())
            .cloned();
        let Some(memory) = reserve(InputPrefixes::budget(items.len())) else {
            metrics::counter!("monoize_responses_prefix_budget_miss_total").increment(1);
            return (crate::upstream::serialized_json_len(body), None);
        };
        let started = std::time::Instant::now();
        let mut writer = io::BufWriter::with_capacity(4096, Sink::new());
        let (prefixes, compact_input) =
            measure_input_items(items, active_payload, cached.as_deref(), &mut writer);
        let baseline = dialect == ResponsesDialect::Codex
            && body["truncation"] != "auto"
            && !prefixes.configuration_update;
        let batch = ToolBatch::from_input(items, &mut writer, active_payload);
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
            baseline,
        );
        let size = prefixes
            .input_bytes
            .saturating_add(items.len().saturating_sub(1))
            .saturating_add(3)
            .saturating_add(non_input_bytes);
        writer.flush().unwrap();
        strict.flush().unwrap();
        // Codex's explicit compatibility digest normally equals strict. Its
        // second writer can therefore measure the immutable controls instead.
        let strict = strict.get_mut().finish();
        let controls = writer.get_mut().finish();
        let basis = Basis {
            input: Mark {
                len: items.len(),
                ..prefixes.input()
            },
            upstream_input: None,
            dialect,
            marks: prefixes.marks,
            phases: prefixes.phases(cached.as_deref()),
            cached_bytes: size,
            baseline: baseline
                .then(|| SessionBaseline::measure(body, controls))
                .flatten(),
            compatibility: if baseline { strict } else { controls },
            strict,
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
                batch,
                prefixes,
                cached,
                compact_size: size,
                compact_input,
                _memory: memory,
            }),
        )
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

    fn controls_match(&self, tip: &Tip) -> bool {
        if self.basis.dialect == ResponsesDialect::Standard {
            return self.basis.compatibility == tip.compatibility;
        }
        if self.basis.baseline.is_none()
            && tip.baseline.as_ref().is_some_and(|old| {
                old.base_effort != old.effective_effort || old.base_tools != old.effective_tools
            })
        {
            // Without a baseline, top-level controls cannot reconstruct prior deltas.
            return false;
        }
        self.basis.strict == tip.strict
            || self
                .basis
                .baseline
                .as_ref()
                .zip(tip.baseline.as_ref())
                .is_some_and(|(new, old)| new.can_follow(old))
    }

    pub(super) fn tail(&self, tip: &Tip, parent_id: &str) -> Option<SendPlan> {
        if self.reset || tip.complete.len == 0 || !self.controls_match(tip) {
            return None;
        }
        if let Some(offset) = self.suffix_offset(tip) {
            return Some(self.suffix_plan(tip, offset, parent_id));
        }
        self.batch.as_ref()?.plan(&tip.semantic, self, parent_id)
    }

    pub(super) fn stored(&self, tip: &Tip) -> Option<usize> {
        if tip.complete.len == 0 || !self.compatible(tip.compatibility) {
            return None;
        }
        self.suffix_offset(tip)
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
fn normalize_output_item(item: &mut Value, ws_model: Option<&str>) {
    crate::urp::encode::openai_responses::sanitize_request_input_item(item);
    // A Monoize peer may wrap encrypted reasoning on egress. The next request
    // is measured after unwrapping, so hash the same payload in this snapshot.
    // Never change the frame sent to the client or skip comparing the payload.
    if let Some(model) = ws_model
        && canonical::kind(item) == Some("reasoning")
        && let Some(value) = item.get("encrypted_content")
        && let Ok(Some(envelope)) = crate::urp::parse_reasoning_envelope(value)
        && envelope.provider_type == crate::urp::ProviderProtocol::Responses.as_str()
        && envelope.model == model
        && envelope.item_id.as_deref() == item.get("id").and_then(Value::as_str)
    {
        item["encrypted_content"] = envelope.payload;
    }
    if canonical::kind(item) == Some("message")
        && let Some(parts) = item.get_mut("content").and_then(Value::as_array_mut)
    {
        for part in parts {
            if part.get("type").is_some_and(|kind| kind == "output_text") {
                part.as_object_mut()
                    .expect("text part")
                    .entry("annotations")
                    .or_insert_with(|| Value::Array(Vec::new()));
            }
        }
    }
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
            without_calls: Some((calls_sha, without_calls_mark)),
            ..self.clone()
        })
    }

    pub(super) fn completed(
        self,
        items: &mut [Value],
        http: bool,
        ws_model: Option<&str>,
    ) -> Option<Tip> {
        if items.is_empty()
            || self
                .upstream_input
                .map_or(self.input.len, |m| m.len.max(self.input.len))
                + items.len()
                > crate::runtime_settings::current().responses_ws_history_max_items
        {
            return None;
        }
        let payload = crate::payload::current();
        let active_payload = payload.as_deref().filter(|p| !p.is_empty());
        let mut writer = io::BufWriter::with_capacity(4096, Sink::new());
        let mut complete = self.upstream_input.unwrap_or(self.input);
        let mut semantic = SemanticOutput::new(&self);
        let mut cached_bytes = self.cached_bytes;
        let mut without_calls = WithoutCallsTracker::new(complete, self.without_calls, http);
        for item in items {
            normalize_output_item(item, ws_model);
            let before = complete;
            let (item_hash, bytes, projected) = measure_item(&mut writer, item, active_payload);
            semantic.append(item, projected, &mut writer, active_payload);
            cached_bytes = cached_bytes.saturating_add(bytes);
            complete.hash = combine_mark_hash(complete.hash, item_hash);
            complete.len += 1;
            without_calls.record_item(
                canonical::kind(item)?,
                item,
                before,
                complete,
                item_hash,
                active_payload,
            );
        }
        Some(Tip {
            compatibility: self.compatibility,
            strict: self.strict,
            complete,
            cached_bytes,
            semantic: semantic.finish(self.marks, self.phases)?,
            baseline: self.baseline,
            without_calls: without_calls.finish(),
        })
    }
}
