use super::*;

pub(in crate::upstream_websocket) enum SendPlan {
    Suffix {
        parent_id: String,
        offset: usize,
    },
    Discrete {
        parent_id: String,
        indices: Vec<usize>,
        call_id_rewrites: HashMap<String, String>,
    },
}

impl SendPlan {
    pub fn parent_id(&self) -> &str {
        match self {
            Self::Suffix { parent_id, .. } | Self::Discrete { parent_id, .. } => parent_id,
        }
    }

    pub fn reused_items(&self, total: usize) -> usize {
        match self {
            Self::Suffix { offset, .. } => *offset,
            Self::Discrete { indices, .. } => total - indices.len(),
        }
    }

    pub fn indices(&self, total: usize) -> impl Iterator<Item = usize> + '_ {
        let (start, indices): (_, &[usize]) = match self {
            Self::Suffix { offset, .. } => (*offset, &[]),
            Self::Discrete { indices, .. } => (total, indices),
        };
        (start..total).chain(indices.iter().copied())
    }

    /// Only lend the rewritten id to the encoder. A replay or HTTP fallback
    /// still owns the exact original item, including a potentially huge result.
    pub fn visit(
        &self,
        items: &mut [Value],
        mut emit: impl FnMut(&Value) -> io::Result<()>,
    ) -> io::Result<()> {
        for index in self.indices(items.len()) {
            let item = &mut items[index];
            if let Self::Discrete {
                call_id_rewrites, ..
            } = self
                && item["type"] == "function_call_output"
                && let Some(id) = item["call_id"]
                    .as_str()
                    .and_then(|s| call_id_rewrites.get(s))
            {
                let original = std::mem::replace(&mut item["call_id"], Value::String(id.clone()));
                let result = emit(item);
                item["call_id"] = original;
                result?;
            } else {
                emit(item)?;
            }
        }
        Ok(())
    }
}

/// `serde_json` uses arbitrary_precision here. Count object members before and
/// after parsing: duplicate keys (including escaped equivalents at any depth)
/// collapse in a Value, but their unquoted colons cannot disappear on the wire.
fn canonical_arguments(item: &Value) -> Option<String> {
    if item["type"] != "function_call" {
        return None;
    }
    let args = item["arguments"].as_str()?;
    let parsed: Value = serde_json::from_str(args).ok()?;
    parsed.as_object()?;
    let mut bytes = args.bytes();
    let mut quoted = false;
    let mut fields = 0;
    while let Some(b) = bytes.next() {
        match b {
            b'\\' if quoted => {
                bytes.next();
            }
            b'"' => quoted = !quoted,
            b':' if !quoted => fields += 1,
            _ => {}
        }
    }
    if fields != field_count(&parsed) {
        return None;
    }
    let mut sorted = Vec::with_capacity(args.len());
    crate::payload::write_json_sorted(&mut sorted, &parsed, None).ok()?;
    String::from_utf8(sorted).ok()
}

fn field_count(value: &Value) -> usize {
    match value {
        Value::Array(a) => a.iter().map(field_count).sum(),
        Value::Object(obj) => obj.len() + obj.values().map(field_count).sum::<usize>(),
        _ => 0,
    }
}

pub(super) fn input_hash(
    writer: &mut io::BufWriter<Sink>,
    hash: Digest,
    item: &Value,
    payload: Option<&crate::payload::Payload>,
    semantic: bool,
) -> (Digest, usize) {
    if semantic
        && let Some(args) = canonical_arguments(item)
        && item["arguments"] != args
    {
        let args = Value::String(args);
        let mut entries: Vec<_> = item
            .as_object()
            .expect("function call")
            .iter()
            .map(|(key, value)| (key, if key == "arguments" { &args } else { value }))
            .collect();
        entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
        write_sorted_entries(writer, entries, payload).expect("JSON function call");
        writer.flush().expect("digest function call");
        let next = combine_mark_hash(hash, writer.get_mut().finish());
        // Wire sizing and billing always use the original spelling.
        return (next, crate::payload::expanded_json_len(item));
    }
    extend_with_payload(writer, hash, item, payload)
}

struct IssuedCall {
    item_id: Option<String>,
    call_id: String,
    name: String,
    canonical_args_hash: Digest,
}

impl IssuedCall {
    fn parse(item: &Value, args: &str) -> Option<Self> {
        if item.get("status").is_some_and(|v| v != "completed")
            || item.as_object()?.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "type" | "id" | "call_id" | "name" | "arguments" | "status"
                )
            })
        {
            return None;
        }
        let item_id = match item.get("id") {
            Some(id) => Some(id.as_str()?.to_owned()),
            None => None,
        };
        Some(Self {
            item_id,
            call_id: item["call_id"]
                .as_str()
                .filter(|id| !id.is_empty())?
                .to_owned(),
            name: item["name"].as_str()?.to_owned(),
            canonical_args_hash: crate::keyed_hash::digest_bytes(args.as_bytes()),
        })
    }

    fn accepts_id(&self, id: &str) -> bool {
        id == self.call_id || (id.starts_with("fc_") && Some(id) == self.item_id.as_deref())
    }

    fn matches(&self, echoed: &Self) -> bool {
        self.accepts_id(&echoed.call_id)
            && (echoed.item_id.is_none() || self.item_id == echoed.item_id)
            && self.name == echoed.name
            && self.canonical_args_hash == echoed.canonical_args_hash
    }
}

pub(super) struct ToolBatch {
    end: usize,
    pairs: Vec<(IssuedCall, String)>,
}

impl ToolBatch {
    pub(super) fn from_input(items: &[Value]) -> Option<Self> {
        let users = items
            .iter()
            .rev()
            .take_while(|item| {
                item["role"] == "user" && item.get("type").is_none_or(|t| t == "message")
            })
            .count();
        let end = items.len() - users;
        let mut pairs = Vec::new();
        for pair in items[..end].rchunks_exact(2) {
            if pair[1]["type"] != "function_call_output" || pair[0]["type"] != "function_call" {
                break;
            }
            let Some(args) = canonical_arguments(&pair[0]) else {
                break;
            };
            let Some(call) = IssuedCall::parse(&pair[0], &args) else {
                break;
            };
            pairs.push((call, pair[1]["call_id"].as_str()?.to_owned()));
        }
        (!pairs.is_empty()).then_some(Self { end, pairs })
    }

    pub(super) fn plan(
        &self,
        tip: &SemanticTip,
        history: &History,
        parent_id: &str,
    ) -> Option<SendPlan> {
        let n = tip.issued_calls.len();
        let start = tip.call_prefix.len;
        if n == 0
            || start + n * 2 != self.end
            || !(history.contains(tip.call_prefix) || history.contains(tip.plain_call_prefix))
        {
            return None;
        }
        let mut rewrites = HashMap::new();
        let pairs = self.pairs.get(..n)?.iter().rev();
        for (issued, (echo, output_id)) in tip.issued_calls.iter().zip(pairs) {
            if !issued.matches(echo) || !issued.accepts_id(output_id) {
                return None;
            }
            if *output_id != issued.call_id {
                rewrites.insert(output_id.clone(), issued.call_id.clone());
            }
        }
        let indices = (start + 1..self.end)
            .step_by(2)
            .chain(self.end..history.basis.input.len)
            .collect();
        Some(SendPlan::Discrete {
            parent_id: parent_id.to_owned(),
            indices,
            call_id_rewrites: rewrites,
        })
    }
}

pub(super) struct SemanticTip {
    pub(super) visible_mark: Mark,
    pub(super) plain_mark: Mark,
    call_prefix: Mark,
    plain_call_prefix: Mark,
    issued_calls: Arc<[IssuedCall]>,
    _memory: ByteCharge,
}

pub(super) struct VisibleOutput {
    mark: Mark,
    plain: Mark,
    call_prefix: Mark,
    plain_call_prefix: Mark,
    calls: Vec<IssuedCall>,
}

impl VisibleOutput {
    pub(super) fn new(input: Mark) -> Self {
        Self {
            mark: input,
            plain: input,
            call_prefix: input,
            plain_call_prefix: input,
            calls: Vec::new(),
        }
    }

    pub(super) fn prepare(&mut self, item: &mut Value) -> bool {
        if item["type"] == "reasoning" || blank_commentary(item) {
            return false;
        }
        if let Some(args) = canonical_arguments(item) {
            let call = IssuedCall::parse(item, &args);
            item["arguments"] = Value::String(args);
            if let Some(call) = call {
                if self.calls.is_empty() {
                    self.call_prefix = self.mark;
                    self.plain_call_prefix = self.plain;
                }
                self.calls.push(call);
                return true;
            }
        }
        self.calls.clear();
        true
    }

    pub(super) fn append(&mut self, item_hash: Digest, plain_hash: Digest) {
        let same = self.mark == self.plain && item_hash == plain_hash;
        self.mark.hash = combine_mark_hash(self.mark.hash, item_hash);
        self.mark.len += 1;
        if same {
            self.plain = self.mark;
        } else {
            self.plain.hash = combine_mark_hash(self.plain.hash, plain_hash);
            self.plain.len += 1;
        }
    }

    pub(super) fn finish(self) -> Option<Arc<SemanticTip>> {
        let bytes = self
            .calls
            .iter()
            .map(|c| {
                size_of::<IssuedCall>()
                    + c.call_id.len()
                    + c.name.len()
                    + c.item_id.as_ref().map_or(0, String::len)
            })
            .sum::<usize>();
        Some(Arc::new(SemanticTip {
            visible_mark: self.mark,
            plain_mark: self.plain,
            call_prefix: self.call_prefix,
            plain_call_prefix: self.plain_call_prefix,
            issued_calls: self.calls.into(),
            _memory: reserve(bytes + size_of::<SemanticTip>())?,
        }))
    }
}

/// Translated single-text assistant turns use the Responses easy input form.
/// Keep the array projection whenever collapsing it could hide another field.
pub(super) fn plain_assistant_echo(item: &mut Value) -> bool {
    if item["type"] != "message"
        || item["role"] != "assistant"
        || item.as_object().is_none_or(|m| m.len() != 3)
    {
        return false;
    }
    let Some([part]) = item["content"].as_array_mut().map(Vec::as_mut_slice) else {
        return false;
    };
    if part["type"] != "output_text"
        || !part["text"].is_string()
        || part["annotations"].as_array().is_none_or(|v| !v.is_empty())
        || part
            .get("logprobs")
            .is_some_and(|p| p.as_array().is_none_or(|v| !v.is_empty()))
        || part
            .as_object()
            .unwrap()
            .keys()
            .any(|k| !matches!(k.as_str(), "type" | "text" | "annotations" | "logprobs"))
    {
        return false;
    }
    let text = part["text"].take();
    item["content"] = text;
    true
}

fn blank_commentary(item: &Value) -> bool {
    if item["type"] != "message" || item["role"] != "assistant" || item["phase"] != "commentary" {
        return false;
    }
    let empty = |value: &Value| {
        value.is_null()
            || value.as_array().is_some_and(Vec::is_empty)
            || value.as_str().is_some_and(|s| s.trim().is_empty())
    };
    let blank = |part: &Value| {
        [
            "text",
            "refusal",
            "annotations",
            "tool_calls",
            "tools",
            "function_call",
        ]
        .iter()
        .all(|key| empty(&part[*key]))
    };
    blank(item)
        && (empty(&item["content"])
            || item["content"].as_array().is_some_and(|parts| {
                parts
                    .iter()
                    .all(|p| matches!(p["type"].as_str(), Some("output_text" | "text")) && blank(p))
            }))
}

#[derive(Clone)]
pub(in crate::upstream_websocket) struct SessionBaseline {
    pub base_effort: Option<String>,
    pub effective_effort: Option<String>,
    pub base_tools: Option<Arc<Vec<Value>>>,
    pub effective_tools: Option<Arc<Vec<Value>>>,
    non_updatable_strict: Digest,
    base_memory: Option<Arc<ByteCharge>>,
    effective_memory: Option<Arc<ByteCharge>>,
}

impl SessionBaseline {
    pub(super) fn measure(body: &Value, non_updatable_strict: Digest) -> Option<Arc<Self>> {
        let effort = match body.pointer("/reasoning/effort") {
            None => None,
            Some(value) => Some(value.as_str()?.to_owned()),
        };
        let (tools, memory) = match body.get("tools") {
            None => (None, None),
            Some(value) => {
                // A retained baseline must never reference a request-local spool.
                if crate::payload::ws_spool_bytes(value) != 0 {
                    return None;
                }
                let memory = reserve(resident_value(value))?;
                (
                    Some(Arc::new(value.as_array()?.clone())),
                    Some(Arc::new(memory)),
                )
            }
        };
        Some(Arc::new(Self {
            base_effort: effort.clone(),
            effective_effort: effort,
            base_tools: tools.clone(),
            effective_tools: tools,
            non_updatable_strict,
            base_memory: memory.clone(),
            effective_memory: memory,
        }))
    }

    pub(super) fn can_follow(&self, prev: &Self) -> bool {
        let stable = |s: &Option<String>| {
            matches!(
                s.as_deref(),
                Some("minimal" | "low" | "medium" | "high" | "xhigh" | "max")
            )
        };
        if self.non_updatable_strict != prev.non_updatable_strict
            || (self.effective_effort != prev.effective_effort
                && !(stable(&self.effective_effort) && stable(&prev.effective_effort)))
        {
            return false;
        }
        match (&self.effective_tools, &prev.effective_tools) {
            (Some(new), Some(old)) => new.starts_with(old),
            (Some(new), None) => !new.is_empty(),
            (None, old) => old.is_none(),
        }
    }

    pub fn inherit(&mut self, prev: &Self) {
        self.base_effort.clone_from(&prev.base_effort);
        self.base_tools.clone_from(&prev.base_tools);
        self.base_memory.clone_from(&prev.base_memory);
        if self.effective_tools == prev.effective_tools {
            self.effective_tools.clone_from(&prev.effective_tools);
            self.effective_memory.clone_from(&prev.effective_memory);
        }
    }

    pub fn reset(&mut self) {
        self.base_effort.clone_from(&self.effective_effort);
        self.base_tools.clone_from(&self.effective_tools);
        self.base_memory.clone_from(&self.effective_memory);
    }
}

impl Basis {
    /// The client keeps its own interleaved ordering. Track the real upstream
    /// ordering separately, so either complete or visible echoes can continue.
    pub(in crate::upstream_websocket) fn advance(
        &mut self,
        parent: Mark,
        plan: &SendPlan,
        items: &mut [Value],
    ) {
        if !self.semantic {
            return;
        }
        let payload = crate::payload::current().filter(|p| !p.is_empty());
        let mut writer = io::BufWriter::with_capacity(4096, Sink::new());
        let mut mark = parent;
        plan.visit(items, |item| {
            mark.hash = input_hash(&mut writer, mark.hash, item, payload.as_deref(), true).0;
            mark.len += 1;
            Ok(())
        })
        .expect("history item hash");
        self.upstream_input = Some(mark);
    }

    pub(in crate::upstream_websocket) fn reset_after_replay(&mut self) {
        self.upstream_input = None;
        if let Some((_, projected)) = self.without_calls.take() {
            self.input = projected;
        }
        if let Some(baseline) = &mut self.baseline {
            Arc::make_mut(baseline).reset();
        }
    }
}
