use super::*;
use crate::media::scope;
use crate::payload::{self, Payload, spool_strings};
use crate::urp::Request;
use crate::urp_spine::{
    ChunkedSpine, EncodedItems, Part,
    bookmark::{self, Bookmark, Parsed},
    cache, decode_after,
};
use std::sync::Weak;

// Forks copy only a bounded list of handles. Materialize the parent once for
// URP; do not clone, re-serialize or re-spool it for every appended item.
#[derive(Clone, Default)]
pub(super) struct ItemHistory {
    pub(super) spine: ChunkedSpine,
    pub(super) items: usize,
    pub(super) bytes: usize,
    pub(super) external: usize,
    pub(super) literal: bool,
    pub(super) controls_have_spools: bool,
    /// Where the files in the items are stored, by their id or private address.
    pub(super) file_scopes: HashMap<String, FileScope>,
    pub(super) payload: Arc<Payload>,
    /// An upstream response unknown to this connection that the spine continues.
    pub(super) external_parent: Option<String>,
    pub(super) decoded: DecodedHistory,
}

/// The first items of a history as URP, so that a turn decodes only what the
/// turn before it added. Later turns share the parts.
#[derive(Clone, Default)]
pub(super) struct DecodedHistory {
    items: usize,
    /// The length of their JSON.
    bytes: usize,
    parts: Vec<Arc<Part>>,
    /// The parts of a history at rest, which stay in memory only as long as the prefix pool has
    /// room for them.
    resting: Vec<Weak<Part>>,
    is_pooled: bool,
}

impl DecodedHistory {
    /// Decodes the `items` that follow. The history then has `count` items of `bytes` in total.
    fn add(&mut self, items: Vec<Value>, count: usize, bytes: usize) {
        let part = Part::read(items, self.parts.last().map(Arc::as_ref));
        self.parts.push(Arc::new(part));
        self.items = count;
        self.bytes = bytes;
        self.is_pooled = false;
    }

    /// Leaves the parts to the next turn of a client that sends only what is new. `lane` names it.
    pub(super) fn keep(&mut self, lane: crate::keyed_hash::Digest) {
        if !std::mem::replace(&mut self.is_pooled, true) && !self.parts.is_empty() {
            let heads = self.parts.iter().map(|part| part.head_bytes());
            let bytes = self.bytes + heads.sum::<usize>();
            cache::store(lane, Arc::new(self.parts.clone()), bytes);
        }
    }

    pub(super) fn rest(&mut self) {
        let parts = std::mem::take(&mut self.parts);
        self.resting.extend(parts.iter().map(Arc::downgrade));
    }

    fn awake(&self) -> Self {
        let resting = self.resting.iter().map(Weak::upgrade);
        let parts = resting.chain(self.parts.iter().cloned().map(Some));
        match parts.collect() {
            Some(parts) => Self {
                parts,
                resting: Vec::new(),
                ..*self
            },
            None => Self::default(),
        }
    }
}

/// The history up to a cut of a [`Bookmark`], without what was decoded, and the last part of that.
#[derive(Clone)]
struct Stretch {
    history: ItemHistory,
    part: Arc<Part>,
}

/// Where a turn leaves what it decoded.
pub(super) type DecodedSlot = Arc<StdMutex<Option<DecodedHistory>>>;

pub(crate) struct WsUrpPrefix {
    full_spine: ChunkedSpine,
    prior_spine: ChunkedSpine,
    prior_items: usize,
    prior_bytes: usize,
    decoded: DecodedHistory,
    slot: DecodedSlot,
}

impl WsUrpPrefix {
    /// Takes the `history` with the new items. The decoded one will be in the slot.
    pub(super) fn follow(&mut self, history: &ItemHistory) -> DecodedSlot {
        self.full_spine = history.spine.clone();
        self.slot.clone()
    }

    pub(in crate::handlers) async fn full_input(&self, tail_body: &Value) -> AppResult<Value> {
        let items = self
            .full_spine
            .load_from(0)
            .await
            .map_err(|_| unreadable())?;
        let mut full = tail_body.clone();
        full["input"] = Value::Array(items);
        Ok(full)
    }

    /// Decodes a body that holds only the new items of the turn.
    pub(in crate::handlers) async fn decode(self, tail_body: Value) -> AppResult<Request> {
        let mut decoded = self.decoded;
        if decoded.items < self.prior_items {
            let items = self.prior_spine.load_from(decoded.items).await;
            let items = items.map_err(|_| unreadable())?;
            decoded.add(items, self.prior_items, self.prior_bytes);
        }
        let request = decode_after(&mut decoded.parts, tail_body)?;
        if let Ok(mut slot) = self.slot.lock() {
            *slot = Some(decoded);
        }
        Ok(request)
    }
}

/// Reads a `response.create` that brings the whole conversation again, without the items that the
/// history already has. They stand in no `input`, unlike those of a frame without a history.
/// `None` leaves the frame to a parser that takes everything. `text` holds no spool marker.
pub(super) fn read_create(text: &str, scope: &crate::keyed_hash::Digest) -> Option<WsFrame> {
    if text.len() >= bookmark::MAX_TEXT {
        return None;
    }
    let raw = text.as_bytes();
    let parsed = bookmark::parse::<Stretch>(raw, |at| text.get(at..), scope, "websocket")?;
    let Parsed { body, places, lead } = parsed;
    let Value::Object(mut event) = body else {
        return None;
    };
    // Only the items go to the spool, so that a long instruction does not have to come back in
    // every turn. A marker spelled with escapes takes the parser that knows both.
    if event.values().any(payload::contains_spool_marker) {
        return None;
    }
    let is_create = event["type"] == "response.create";
    let items = event.get_mut("input")?.as_array_mut()?;
    let payload = Arc::new(Payload::default());
    let payload = spool_strings(items, &payload).ok()?.then_some(payload);
    let is_plain = |item: &Value| {
        let mut files = Vec::new();
        collect_file_ids(item, &mut files);
        files.is_empty() && item["type"] != "item_reference"
    };
    let is_complete = lead.as_ref().is_none_or(|lead| !lead.continues());
    let lead = lead.filter(|lead| is_create && items[..lead.stable].iter().all(is_plain));
    let Some(mut lead) = lead else {
        return is_complete.then_some(WsFrame {
            event: Ok(event),
            payload,
            known: None,
        });
    };
    let last = lead.known().next_back();
    let mut history = last.map(|last| last.history.clone()).unwrap_or_default();
    history.decoded = DecodedHistory {
        items: history.items,
        bytes: history.bytes,
        parts: lead.known().map(|it| it.part.clone()).collect(),
        ..DecodedHistory::default()
    };
    if lead.stable > 0 {
        let loose = items.split_off(lead.stable);
        let stable = std::mem::replace(items, loose);
        let added = match &payload {
            Some(_) => EncodedItems::new(&stable),
            None => EncodedItems::of_text(text, &places[..lead.stable]),
        };
        let len = added.len();
        history.push(added).ok()?;
        if let Some(payload) = &payload {
            history.adopt(payload, &stable);
        }
        let (count, bytes) = (history.items, history.bytes);
        payload::sync_scoped(history.payload.clone(), || {
            history.decoded.add(stable, count, bytes);
        });
        let part = history.decoded.parts.last()?.clone();
        let bytes = len + part.head_bytes();
        let history = ItemHistory {
            decoded: DecodedHistory::default(),
            ..history.clone()
        };
        lead.store(Stretch { history, part }, bytes);
    }
    history.decoded.is_pooled = true;
    Some(WsFrame {
        event: Ok(event),
        payload,
        known: Some(history),
    })
}

/// Makes room for histories by giving up those that only save work.
pub(super) fn release_bookmarks(fits: &dyn Fn() -> bool) {
    cache::release::<Bookmark<Stretch>>(fits);
}

fn unreadable() -> AppError {
    AppError::new(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        "unable to load WebSocket transcript",
    )
}

/// Collects the id or private address of every stored file inside raw items.
pub(super) fn collect_file_ids(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_file_ids(item, out);
            }
        }
        Value::Object(map) => {
            for (key, val) in map {
                match (key.as_str(), val) {
                    ("file_id", Value::String(id)) if !id.is_empty() => {
                        out.push(id.clone());
                    }
                    ("file_url" | "image_url" | "url", Value::String(url))
                        if scope::of_address(url).is_some() =>
                    {
                        out.push(url.clone());
                    }
                    _ => collect_file_ids(val, out),
                }
            }
        }
        _ => {}
    }
}

pub(super) fn bind_file(
    scopes: &mut HashMap<String, FileScope>,
    id: String,
    channel: &FileScope,
) -> Result<(), WsError> {
    if let Some(known) = scopes.get(&id) {
        if !scope::fits(known, channel) {
            return Err(WsError::new(
                400,
                "incompatible_file_reference",
                "The file reference cannot be used with this provider or credential scope.",
                Some("input"),
            ));
        }
        return Ok(());
    }
    scopes.insert(id, channel.clone());
    Ok(())
}

fn file_scopes_resident_bytes(scopes: &HashMap<String, FileScope>) -> usize {
    let table = scopes
        .capacity()
        .saturating_mul(size_of::<(String, FileScope)>() + 1);
    scopes.iter().fold(table, |total, (id, scope)| {
        let FileScope {
            protocol: _,
            provider_id,
            channel_id,
            credential_scope,
        } = scope;
        let names = [provider_id, channel_id, credential_scope];
        let names = names.into_iter().flatten().map(String::capacity);
        total.saturating_add(id.capacity() + names.sum::<usize>())
    })
}

pub(super) fn large_text(item: &Value) -> bool {
    let Some(content) = item.get("content") else {
        return false;
    };
    item.get("role").and_then(Value::as_str) == Some("user")
        && (content.as_str().is_some_and(|s| s.len() > payload::CHUNK)
            || content.as_array().is_some_and(|a| {
                a.iter().any(|part| {
                    part.get("text")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.len() > payload::CHUNK)
                })
            }))
}

pub(super) fn pack_user_text(
    mut input: Vec<Value>,
    from: Arc<Payload>,
) -> std::io::Result<(Vec<Value>, Arc<Payload>, usize)> {
    use std::io::Write;
    let storage = Arc::new(Payload::default());
    storage.inherit(&from);
    let mut saved = 0;
    let mut pack = |text: &mut String| -> std::io::Result<()> {
        if text.len() > payload::CHUNK {
            let mut file = payload::SpoolWriter::new()?;
            file.write_all(text.as_bytes())?;
            let marker = storage.insert(file.finish()?);
            saved += serialized_len(text) - (marker.len() + 2);
            *text = marker;
        }
        Ok(())
    };
    for item in &mut input {
        if !large_text(item) {
            continue;
        }
        match item.get_mut("content") {
            Some(Value::String(text)) => pack(text)?,
            Some(Value::Array(parts)) => {
                for part in parts {
                    if matches!(
                        part.get("type").and_then(Value::as_str),
                        Some("text" | "input_text")
                    ) && let Some(Value::String(text)) = part.get_mut("text")
                    {
                        pack(text)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok((input, storage, saved))
}

pub(super) async fn expand_json_with_payload<T: serde::de::DeserializeOwned + Send + 'static>(
    value: Value,
    payload: Arc<Payload>,
) -> std::io::Result<T> {
    tokio::task::spawn_blocking(move || -> std::io::Result<T> {
        let mut bytes = Vec::new();
        payload::write_json(&mut bytes, &value, Some(&payload))?;
        serde_json::from_slice(&bytes).map_err(std::io::Error::other)
    })
    .await
    .map_err(std::io::Error::other)?
}

impl ItemHistory {
    /// Whether a turn can go on without loading the items. It only has to if the controls of the
    /// turn before may have left strings that no item names.
    pub(super) fn is_ready(&self) -> bool {
        !self.controls_have_spools
            && (self.items >= 8 || (self.items > 0 && self.decoded.items == self.items))
    }

    /// What a turn needs of the history that it extends.
    pub(super) fn prefix(&self) -> WsUrpPrefix {
        WsUrpPrefix {
            full_spine: self.spine.clone(),
            prior_spine: self.spine.clone(),
            prior_items: self.items,
            prior_bytes: self.bytes,
            decoded: self.decoded.awake(),
            slot: DecodedSlot::default(),
        }
    }

    /// Takes over the long strings that the new `items` have in `storage`.
    pub(super) fn adopt(&mut self, storage: &Payload, items: &[Value]) {
        let merged = Payload::default();
        merged.inherit(&self.payload);
        for item in items {
            merged.inherit_referenced(storage, item);
        }
        self.payload = Arc::new(merged);
        let extra = spooled_extra(&self.payload, items);
        self.external = self.external.saturating_add(extra);
    }

    /// Logical expanded JSON byte size of the transcript (including disk-spooled
    /// `external` bytes) used for protocol history limits.
    pub(super) fn logical_bytes(&self) -> usize {
        self.bytes.max(2).saturating_add(self.external)
    }

    /// Unshared heap overhead owned directly by this `ItemHistory` (excluding
    /// `Arc`-shared `Snapshot` bodies and `Payload` metadata).
    pub(super) fn own_resident_bytes(&self) -> usize {
        self.spine
            .own_resident_bytes()
            .saturating_add(file_scopes_resident_bytes(&self.file_scopes))
            .saturating_add(self.external_parent.as_ref().map_or(0, String::capacity))
    }

    pub(super) async fn expanded(&self) -> Result<Vec<Value>, WsError> {
        let items = self.load().await?;
        if self.external == 0 {
            return Ok(items);
        }
        expand_json_with_payload(Value::Array(items), self.payload.clone())
            .await
            .map_err(|_| WsError::history_limit())
    }

    // Only externally supplied data reaches this method. Literal markers must
    // never gain meaning by encountering a parent's spool registry.
    pub(super) async fn extend_external(&mut self, items: &[Value]) -> Result<(), WsError> {
        self.prepare_external(items.iter().any(payload::contains_spool_marker))
            .await?;
        self.extend(items).await
    }

    pub(super) async fn prepare_external(&mut self, literal: bool) -> Result<(), WsError> {
        if literal {
            self.decoded = DecodedHistory::default();
            if self.external > 0 {
                let values = self.expanded().await?;
                *self = Self {
                    file_scopes: std::mem::take(&mut self.file_scopes),
                    external_parent: self.external_parent.take(),
                    ..Self::default()
                };
                self.extend(&values).await?;
            }
            self.literal = true;
        }
        Ok(())
    }

    pub(super) async fn extend(&mut self, values: &[Value]) -> Result<(), WsError> {
        if values.is_empty() {
            return Ok(());
        }
        self.push(EncodedItems::new(values))
    }

    pub(super) fn push(&mut self, items: EncodedItems) -> Result<(), WsError> {
        let count = items.count();
        if count == 0 {
            return Ok(());
        }
        let added = items.len() - usize::from(self.items > 0);
        self.spine
            .append(items)
            .map_err(|_| WsError::history_limit())?;
        self.bytes += added;
        self.items += count;
        Ok(())
    }

    pub(super) async fn load(&self) -> Result<Vec<Value>, WsError> {
        let mut parts = self.spine.unique_snapshots();
        let Some(first) = parts.next() else {
            return Ok(Vec::new());
        };
        let mut out: Vec<Value> = first.load().await.map_err(|_| WsError::history_limit())?;
        out.reserve(self.items.saturating_sub(out.len()));
        for part in parts {
            let items: Vec<Value> = part.load().await.map_err(|_| WsError::history_limit())?;
            out.extend(items);
        }
        Ok(out)
    }
}

pub(super) fn serialized_len(value: &(impl serde::Serialize + ?Sized)) -> usize {
    crate::upstream::counted_json_len(value).unwrap_or(usize::MAX)
}

/// How much longer the JSON of `values` gets with the strings that `payload` holds.
pub(super) fn spooled_extra<'a>(
    payload: &Arc<Payload>,
    values: impl IntoIterator<Item = &'a Value>,
) -> usize {
    if payload.is_empty() {
        return 0;
    }
    let extra = |value| {
        if payload::contains_spool_marker(value) {
            payload::expanded_json_len(value).saturating_sub(serialized_len(value))
        } else {
            0
        }
    };
    payload::sync_scoped(payload.clone(), || {
        values.into_iter().map(extra).fold(0, usize::saturating_add)
    })
}
