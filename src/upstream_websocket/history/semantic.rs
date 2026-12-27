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
                && matches!(
                    canonical::kind(item),
                    Some("function_call_output" | "custom_tool_call_output")
                )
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

#[derive(Clone, Copy, Default)]
struct Pair {
    mark: Mark,
    plain: Digest,
}

impl Pair {
    fn append(&mut self, item: &canonical::Item) {
        let same = self.mark.hash == self.plain && item.hash == item.plain;
        self.mark.hash = combine_mark_hash(self.mark.hash, item.hash);
        self.mark.len += 1;
        self.plain = if same {
            self.mark.hash
        } else {
            combine_mark_hash(self.plain, item.plain)
        };
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Marks {
    all: Pair,
    visible: Pair,
}

type Phase = (usize, Digest);

impl Marks {
    fn reasoning_count(self) -> usize {
        self.all.mark.len - self.visible.mark.len
    }

    fn append(&mut self, item: &canonical::Item, phases: &mut Vec<Phase>) {
        self.all.append(item);
        if !item.reasoning {
            if self.all.mark.len == self.visible.mark.len + 1 {
                self.visible = self.all;
            } else {
                self.visible.append(item);
            }
            if let Some(phase) = item.phase {
                phases.push((self.visible.mark.len, phase));
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct SemanticPrefix {
    hash: Digest,
    plain: Digest,
    offset: usize,
}

impl SemanticPrefix {
    fn new(pair: Pair, offset: usize) -> Self {
        Self {
            hash: pair.mark.hash,
            plain: pair.plain,
            offset,
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct InputPrefixes {
    strict: Vec<Digest>,
    all: Vec<SemanticPrefix>,
    visible: Vec<SemanticPrefix>,
    reasoning_counts: Vec<usize>,
    shells: Vec<std::ops::Range<usize>>,
    phases: Vec<Phase>,
    pub(super) marks: Marks,
    pub(super) configuration_update: bool,
    pub(in crate::upstream_websocket) input_bytes: usize,
}

/// Where the prefixes of an input ended at some point, to go back there.
#[derive(Clone, Copy)]
pub(in crate::upstream_websocket) struct InputEnd {
    pub(in crate::upstream_websocket) items: usize,
    bytes: usize,
    marks: Marks,
    configuration_update: bool,
}

impl InputPrefixes {
    pub(in crate::upstream_websocket) fn budget(n: usize) -> usize {
        (n + 1) * (size_of::<Digest>() + 2 * size_of::<SemanticPrefix>() + size_of::<usize>())
            + n * (size_of::<Phase>() + size_of::<usize>())
    }

    pub(in crate::upstream_websocket) fn len(&self) -> usize {
        self.strict.len() - 1
    }

    pub(super) fn input(&self) -> Mark {
        Mark {
            len: self.len(),
            hash: *self.strict.last().expect("prefix seed"),
        }
    }

    pub(super) fn phases(&self, base: Option<&Self>) -> Arc<[Phase]> {
        let prior = base.map_or(&[][..], |p| p.phases.as_slice());
        prior.iter().chain(&self.phases).copied().collect()
    }

    /// A transient history borrows the immutable cached tracks. Only the
    /// suffix gets allocated and hashed; offsets remain absolute in both.
    pub(in crate::upstream_websocket) fn suffix(base: Option<&Self>, n: usize) -> Self {
        let mut out = Self {
            strict: Vec::with_capacity(n + 1),
            all: Vec::with_capacity(n + 1),
            visible: Vec::with_capacity(n + 1),
            reasoning_counts: Vec::with_capacity(n + 1),
            shells: Vec::new(),
            marks: base.map_or_else(Marks::default, |p| p.marks),
            configuration_update: base.is_some_and(|p| p.configuration_update),
            input_bytes: base.map_or(0, |p| p.input_bytes),
            phases: Vec::new(),
        };
        out.strict
            .push(base.map_or_else(Digest::default, |p| p.input().hash));
        out.all
            .push(base.map_or_else(SemanticPrefix::default, |p| *p.all.last().unwrap()));
        out.visible
            .push(base.map_or_else(SemanticPrefix::default, |p| *p.visible.last().unwrap()));
        out.reasoning_counts.push(out.marks.reasoning_count());
        out
    }

    pub(super) fn append(
        &mut self,
        writer: &mut io::BufWriter<Sink>,
        item: &Value,
        offset: usize,
        payload: Option<&crate::payload::Payload>,
    ) -> usize {
        let (strict, bytes, projected) = measure_item(writer, item, payload);
        self.strict
            .push(combine_mark_hash(*self.strict.last().unwrap(), strict));
        self.input_bytes = self.input_bytes.saturating_add(bytes);
        self.configuration_update |= item
            .get("type")
            .is_some_and(|kind| kind == "configuration_update");
        if let Some(projected) = projected {
            self.marks.append(&projected, &mut self.phases);
            self.all.push(SemanticPrefix::new(self.marks.all, offset));
            if !projected.reasoning {
                self.visible
                    .push(SemanticPrefix::new(self.marks.visible, offset));
            }
        } else if let Some(run) = self.shells.last_mut()
            && run.end == offset - 1
        {
            run.end = offset;
        } else {
            self.shells.push(offset - 1..offset);
        }
        self.reasoning_counts.push(self.marks.reasoning_count());
        bytes
    }

    pub(in crate::upstream_websocket) fn end(&self) -> InputEnd {
        InputEnd {
            items: self.len(),
            bytes: self.input_bytes,
            marks: self.marks,
            configuration_update: self.configuration_update,
        }
    }

    /// Forgets every item after an earlier [`InputPrefixes::end`] of the same input.
    pub(in crate::upstream_websocket) fn rewind(&mut self, end: &InputEnd) {
        let visible = end.marks.visible.mark.len;
        self.strict.truncate(end.items + 1);
        self.reasoning_counts.truncate(end.items + 1);
        self.all.truncate(end.marks.all.mark.len + 1);
        self.visible.truncate(visible + 1);
        self.phases
            .truncate(self.phases.partition_point(|(at, _)| *at <= visible));
        self.shells
            .truncate(self.shells.partition_point(|run| run.start < end.items));
        if let Some(run) = self.shells.last_mut() {
            run.end = run.end.min(end.items);
        }
        self.input_bytes = end.bytes;
        self.marks = end.marks;
        self.configuration_update = end.configuration_update;
    }

    fn after_shells(&self, offset: usize) -> usize {
        let i = self.shells.partition_point(|run| run.end <= offset);
        self.shells
            .get(i)
            .filter(|run| run.contains(&offset))
            .map_or(offset, |run| run.end)
    }
}

impl History {
    fn prefix<T>(&self, index: usize, track: fn(&InputPrefixes) -> &[T]) -> Option<&T> {
        let Some(base) = self.cached.as_deref() else {
            return track(&self.prefixes).get(index);
        };
        let prior = track(base);
        if index < prior.len() {
            prior.get(index)
        } else {
            track(&self.prefixes).get(index - (prior.len() - 1))
        }
    }

    pub(in crate::upstream_websocket) fn contains(&self, mark: Mark) -> bool {
        self.prefix(mark.len, |p| &p.strict) == Some(&mark.hash)
    }

    /// The plain tracks permit omissions, not replacements. Compare only
    /// phases actually supplied by the client, indexed by visible item.
    fn phases_match(&self, tip: &SemanticTip, len: usize) -> bool {
        self.basis
            .phases
            .iter()
            .take_while(|(i, _)| *i <= len)
            .all(|phase| {
                tip.phases
                    .binary_search_by_key(&phase.0, |p| p.0)
                    .is_ok_and(|i| tip.phases[i] == *phase)
            })
    }

    fn semantic_offset(&self, tip: &SemanticTip, marks: Marks, calls: bool) -> Option<usize> {
        let all = marks.all;
        let visible = marks.visible;
        if (all.mark.len != 0 || calls)
            && let Some(entry) = self.prefix(all.mark.len, |p| &p.all)
            && (entry.hash == all.mark.hash
                || (entry.plain == all.plain
                    && self.prefix(entry.offset, |p| &p.reasoning_counts)
                        == Some(&marks.reasoning_count())
                    && self.phases_match(tip, visible.mark.len)))
        {
            return Some(entry.offset);
        }
        if visible.mark.len == 0 && !calls {
            return None;
        }
        let entry = self.prefix(visible.mark.len, |p| &p.visible)?;
        if entry.hash != visible.mark.hash
            && (entry.plain != visible.plain || !self.phases_match(tip, visible.mark.len))
        {
            return None;
        }
        let count = *self.prefix(entry.offset, |p| &p.reasoning_counts)?;
        if count != 0
            && !(count == tip.basis_reasoning_count
                && self
                    .prefix(tip.basis_sem_all.len, |p| &p.all)
                    .is_some_and(|e| e.hash == tip.basis_sem_all.hash))
        {
            return None;
        }
        // A trailing reasoning item cannot masquerade as a new suffix when
        // the preceding visible prefix matches but its cipher does not.
        if self
            .prefix(visible.mark.len + count + 1, |p| &p.all)
            .is_some_and(|next| {
                self.prefix(next.offset, |p| &p.reasoning_counts)
                    .is_some_and(|n| *n > count)
            })
        {
            return None;
        }
        Some(entry.offset)
    }

    fn after_shells(&self, offset: usize) -> usize {
        // A single run can straddle the immutable prefix and the new suffix.
        let cut = self
            .cached
            .as_ref()
            .map_or(offset, |base| base.after_shells(offset));
        self.prefixes.after_shells(cut)
    }

    pub(super) fn suffix_offset(&self, tip: &Tip) -> Option<usize> {
        // The semantic track agrees wherever the strict one does.
        let offset = self.semantic_offset(&tip.semantic, tip.semantic.end, false)?;
        Some(self.after_shells(offset))
    }

    pub(super) fn suffix_plan(&self, tip: &Tip, offset: usize, parent_id: &str) -> SendPlan {
        // A single echoed call may match exactly while its result names the
        // server item (fc_...) instead of the issued call_id.
        if let Some(batch) = &self.batch
            && offset + 1 == batch.end
            && let Some(issued) = tip.semantic.issued_calls.last()
            && let Some((_, id)) = batch.pairs.first()
            && *id != issued.call_id
            && issued.accepts_id(id)
        {
            return SendPlan::Discrete {
                parent_id: parent_id.to_owned(),
                indices: (offset..self.basis.input.len).collect(),
                call_id_rewrites: HashMap::from([(id.clone(), issued.call_id.clone())]),
            };
        }
        SendPlan::Suffix {
            parent_id: parent_id.to_owned(),
            offset,
        }
    }
}

struct IssuedCall {
    item_id: Option<String>,
    call_id: String,
    signature: Digest,
}

impl IssuedCall {
    fn parse(
        item: &Value,
        writer: &mut io::BufWriter<Sink>,
        payload: Option<&crate::payload::Payload>,
    ) -> Option<Self> {
        let field = match canonical::kind(item)? {
            "function_call" => "arguments",
            "custom_tool_call" => "input",
            _ => return None,
        };
        item["name"].as_str()?;
        item[field].as_str()?;
        Some(Self {
            item_id: item
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| s.starts_with("fc_"))
                .map(str::to_owned),
            call_id: item["call_id"]
                .as_str()
                .filter(|id| !id.is_empty())?
                .to_owned(),
            signature: issued_signature(writer, item, payload)?,
        })
    }

    fn accepts_id(&self, id: &str) -> bool {
        id == self.call_id || Some(id) == self.item_id.as_deref()
    }
}

pub(super) struct ToolBatch {
    end: usize,
    pairs: Vec<(IssuedCall, String)>,
}

impl ToolBatch {
    pub(super) fn from_input(
        items: &[Value],
        writer: &mut io::BufWriter<Sink>,
        payload: Option<&crate::payload::Payload>,
    ) -> Option<Self> {
        let users = items
            .iter()
            .rev()
            .take_while(|item| item["role"] == "user" && canonical::kind(item) == Some("message"))
            .count();
        let end = items.len() - users;
        let mut pairs = Vec::new();
        for pair in items[..end].rchunks_exact(2) {
            if !matches!(
                (canonical::kind(&pair[0]), canonical::kind(&pair[1])),
                (Some("function_call"), Some("function_call_output"))
                    | (Some("custom_tool_call"), Some("custom_tool_call_output"))
            ) {
                break;
            }
            let Some(out_id) = pair[1]["call_id"].as_str() else {
                break;
            };
            let Some(call) = IssuedCall::parse(&pair[0], writer, payload) else {
                break;
            };
            pairs.push((call, out_id.to_owned()));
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
        if n == 0 || n > self.pairs.len() {
            return None;
        }
        let start = self.end - n * 2;
        let prefix_end = history.semantic_offset(tip, tip.call_prefix, true)?;
        if history.after_shells(prefix_end) != start {
            return None;
        }
        let mut rewrites = HashMap::new();
        for (issued, (echo, output_id)) in tip.issued_calls.iter().zip(self.pairs[..n].iter().rev())
        {
            if !issued.accepts_id(&echo.call_id)
                || issued.signature != echo.signature
                || !issued.accepts_id(output_id)
            {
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
    end: Marks,
    basis_sem_all: Mark,
    basis_reasoning_count: usize,
    phases: Arc<[Phase]>,
    call_prefix: Marks,
    issued_calls: Arc<[IssuedCall]>,
    _memory: ByteCharge,
}

impl SemanticTip {
    pub(super) fn ends_in_call(&self) -> bool {
        !self.issued_calls.is_empty()
    }
}

pub(super) struct SemanticOutput {
    marks: Marks,
    call_prefix: Marks,
    phases: Vec<Phase>,
    calls: Vec<IssuedCall>,
}

impl SemanticOutput {
    pub(super) fn new(basis: &Basis) -> Self {
        Self {
            marks: basis.marks,
            call_prefix: basis.marks,
            phases: Vec::new(),
            calls: Vec::new(),
        }
    }

    pub(super) fn append(
        &mut self,
        item: &Value,
        projected: Option<canonical::Item>,
        writer: &mut io::BufWriter<Sink>,
        payload: Option<&crate::payload::Payload>,
    ) {
        let Some(projected) = projected else {
            return;
        };
        if let Some(call) = IssuedCall::parse(item, writer, payload) {
            if self.calls.is_empty() {
                self.call_prefix = self.marks;
            }
            self.calls.push(call);
        } else if !projected.reasoning {
            self.calls.clear();
        }
        self.marks.append(&projected, &mut self.phases);
    }

    pub(super) fn finish(self, basis: Marks, phases: Arc<[Phase]>) -> Option<Arc<SemanticTip>> {
        let bytes = self
            .calls
            .iter()
            .map(|c| {
                size_of::<IssuedCall>()
                    + c.call_id.len()
                    + c.item_id.as_ref().map_or(0, String::len)
            })
            .sum::<usize>()
            + (phases.len() + self.phases.len()) * size_of::<Phase>();
        let memory = reserve(bytes + size_of::<SemanticTip>())?;
        let phases = if self.phases.is_empty() {
            phases
        } else {
            phases.iter().copied().chain(self.phases).collect()
        };
        Some(Arc::new(SemanticTip {
            end: self.marks,
            basis_sem_all: basis.all.mark,
            basis_reasoning_count: basis.reasoning_count(),
            phases,
            call_prefix: self.call_prefix,
            issued_calls: self.calls.into(),
            _memory: memory,
        }))
    }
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
        let payload = crate::payload::current().filter(|p| !p.is_empty());
        let mut writer = io::BufWriter::with_capacity(4096, Sink::new());
        let mut mark = parent;
        plan.visit(items, |item| {
            mark.hash = extend_with_payload(&mut writer, mark.hash, item, payload.as_deref()).0;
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
