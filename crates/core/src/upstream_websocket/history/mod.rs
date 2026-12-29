mod calls;
mod canonical;
mod semantic;
mod snapshot;
pub(crate) use calls::unanswered_calls;
pub(super) use semantic::{InputEnd, InputPrefixes};
use semantic::{Marks, SemanticOutput, SemanticTip, ToolBatch};
pub(super) use semantic::{SendPlan, SessionBaseline};
use snapshot::*;
pub(super) use snapshot::{Digest, digest, reserve, reserve_ws_snapshot_bytes};
pub(crate) use snapshot::{
    publish_history_usage, save_ws_snapshot, save_ws_snapshot_raw, set_ws_snapshot_reclaimer,
};

use super::prepared_prefix::encode_items;
use super::*;
use crate::urp::{
    ChatDialect, ForwardPolicy, Layout, Losses, Protocol, Target, Transcript,
    capabilities::{ResolvedModelCapabilities, builtin_protocol_baseline},
    codec::{Upstream, responses},
    compat,
    reasoning::ReasoningBudgetTiers,
};
use ring::digest::Context as Sha;
use std::io::{self, Write};

const COMPACT_INPUT_MAX_BYTES: usize = 128 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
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
    ongoing: bool,
    replaces_input: bool,
    pub baseline: Option<Arc<SessionBaseline>>,
    /// Controls an explicit parent depends on.
    compatibility: Digest,
    /// Every control except delivery options, including Codex session controls.
    strict: Digest,
    /// Carried forward across turns when the encoder left out unanswered calls
    /// of an earlier turn, so later continuations still match upstream.
    without_calls: Option<(Sha, Mark)>,
}

pub(super) type ProjectedBase = (Mark, Sha, Mark);

/// Result of an explicit continuation match. When `projected_base` is `Some`,
/// the match relied on `Tip::without_calls`, so the next turn's `Basis` must
/// extend both `complete` (the real complete upstream history including
/// unanswered calls) and `without_calls` (the projection that requests hold,
/// so subsequent turns also continue on the same socket).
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
    /// The model had answered before. A first answer often stays the only one.
    pub ongoing: bool,
    pub baseline: Option<Arc<SessionBaseline>>,
    without_calls: Option<(Sha, Digest, Mark)>,
}

impl Tip {
    /// Whether the model still waits for the result of a tool.
    pub(super) fn ends_in_call(&self) -> bool {
        self.semantic.ends_in_call()
    }
}

pub(crate) struct History {
    pub(super) basis: Basis,
    reset: bool,
    /// The calls that the request left out, and where its last user messages begin.
    unanswered_calls: Option<(Digest, usize)>,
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
                crate::payload::write_json(input, item, None).expect("JSON item");
            } else {
                compact_input = None;
            }
        }
    }
    (prefixes, compact_input)
}

impl History {
    pub(super) fn extend_cached_input_hashes(prefixes: &mut InputPrefixes, items: &[Value]) {
        let payload = crate::payload::current().filter(|p| !p.is_empty());
        let mut writer = io::BufWriter::with_capacity(4096, Sink::new());
        for item in items {
            prefixes.append(&mut writer, item, prefixes.len() + 1, payload.as_deref());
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
        let cached = cached_prefix.filter(|p| p.len() <= items.len()).cloned();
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
        let replaces_input = items.last().is_some_and(responses::compaction_trigger);
        let basis = Basis {
            input: Mark {
                len: items.len(),
                ..prefixes.input()
            },
            upstream_input: None,
            dialect,
            marks: prefixes.marks,
            phases: prefixes.phases(cached.as_deref()),
            cached_bytes: if replaces_input {
                non_input_bytes
            } else {
                size
            },
            ongoing: items.iter().any(canonical::is_model_output),
            replaces_input,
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
                unanswered_calls: None,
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

    pub(super) fn bind_unanswered_calls(&mut self, calls: Digest, body: &Value) {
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
            self.unanswered_calls = Some((calls, items.len() - suffix));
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
            let (actual, first_user) = self.unanswered_calls?;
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
}

impl WithoutCallsTracker {
    fn new(input: Mark, prev: Option<(Sha, Mark)>, replays_calls: bool) -> Self {
        let (mark, sink, count) = match prev.filter(|_| replays_calls) {
            Some((sha, mark)) => (mark, Some(CallSink::resume(sha)), 1),
            None => (input, replays_calls.then(CallSink::new), 0),
        };
        Self { mark, sink, count }
    }

    /// Adds an item of the output. The next request holds it unless it is a call without a result.
    fn record_item(
        &mut self,
        item: &Value,
        before: Mark,
        complete: Mark,
        item_hash: Digest,
        payload: Option<&crate::payload::Payload>,
    ) {
        let Some(sink) = &mut self.sink else {
            return;
        };
        let call = match canonical::kind(item) {
            Some("function_call" | "custom_tool_call") => responses::read_items(vec![item.clone()]),
            _ => Transcript::default(),
        };
        if let Some(call) = compat::request::unanswered_calls(&call.nodes).next() {
            self.count += 1;
            if calls::write_call(sink, call, payload).is_none() {
                self.sink = None;
            }
        } else if self.mark == before {
            self.mark = complete;
        } else {
            self.mark.hash = combine_mark_hash(self.mark.hash, item_hash);
            self.mark.len += 1;
        }
    }

    fn finish(self) -> Option<(Sha, Digest, Mark)> {
        let sink = self.sink.filter(|_| self.count != 0)?;
        Some((sink.state(), sink.finish(), self.mark))
    }
}

/// The input items with which the next request repeats an output. A client of another protocol
/// writes them in its own way, which only the semantic track forgives.
fn replay(output: Transcript) -> Option<Vec<Value>> {
    // Only a request of another protocol depends on what the model can do.
    static CAPABILITIES: std::sync::LazyLock<ResolvedModelCapabilities> =
        std::sync::LazyLock::new(|| builtin_protocol_baseline(Some(Protocol::Responses), None));
    let mut losses = Losses::default();
    let mut request = Request {
        input: output,
        native: Some(Native::new(Protocol::Responses, Layout::default())),
        ..Request::default()
    };
    let policy = ForwardPolicy {
        target: Target {
            protocol: Protocol::Responses,
            dialect: ChatDialect::Generic,
        },
        allowed: &[],
        blocked: &[],
        fallback: true,
    };
    policy.apply(&mut request, &mut losses);
    let upstream = Upstream {
        dialect: ChatDialect::Generic,
        capabilities: &CAPABILITIES,
        budgets: &ReasoningBudgetTiers::default(),
    };
    encode_items(request, &upstream, &mut losses).ok()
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

    /// The state of the conversation after `output`. `replays_calls` says that the next request can
    /// name this response and leave out its calls.
    pub(super) fn completed(mut self, output: Transcript, replays_calls: bool) -> Option<Tip> {
        if self.replaces_input {
            // Match the next request against the replacement window. The upstream already
            // knows the checkpoint by id, so it should get only the suffix on this socket.
            self.input = Mark::default();
            self.upstream_input = None;
            self.marks = Marks::default();
            self.phases = Arc::default();
            self.without_calls = None;
        }
        let items = replay(output)?;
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
        let mut without_calls =
            WithoutCallsTracker::new(complete, self.without_calls, replays_calls);
        for item in &items {
            canonical::kind(item)?;
            let before = complete;
            let (item_hash, bytes, projected) = measure_item(&mut writer, item, active_payload);
            semantic.append(item, projected, &mut writer, active_payload);
            cached_bytes = cached_bytes.saturating_add(bytes);
            complete.hash = combine_mark_hash(complete.hash, item_hash);
            complete.len += 1;
            without_calls.record_item(item, before, complete, item_hash, active_payload);
        }
        Some(Tip {
            compatibility: self.compatibility,
            strict: self.strict,
            complete,
            cached_bytes,
            ongoing: self.ongoing,
            semantic: semantic.finish(self.marks, self.phases)?,
            baseline: self.baseline,
            without_calls: without_calls.finish(),
        })
    }
}
