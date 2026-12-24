use super::*;
use crate::media::scope;
use crate::urp::{Request, Transcript, codec::responses::read_items};
use crate::urp_spine::{ChunkedSpine, EncodedItems, decode_after};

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
    pub(super) payload: Arc<crate::payload::Payload>,
    /// An upstream response unknown to this connection that the spine continues.
    pub(super) external_parent: Option<String>,
    pub(super) decoded: DecodedHistory,
}

/// The first items of a history as URP, so that a turn decodes only what the
/// turn before it added. Later turns share the parts.
#[derive(Clone, Default)]
pub(super) struct DecodedHistory {
    items: usize,
    parts: Vec<Arc<Transcript>>,
}

/// Where a turn leaves what it decoded.
pub(super) type DecodedSlot = Arc<StdMutex<Option<DecodedHistory>>>;

pub(crate) struct WsUrpPrefix {
    full_spine: ChunkedSpine,
    prior_spine: ChunkedSpine,
    prior_items: usize,
    decoded: DecodedHistory,
    slot: DecodedSlot,
}

impl WsUrpPrefix {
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
            let part = read_items(items.map_err(|_| unreadable())?);
            decoded.parts.push(Arc::new(part));
            decoded.items = self.prior_items;
        }
        let request = decode_after(&decoded.parts, tail_body)?;
        if let Ok(mut slot) = self.slot.lock() {
            *slot = Some(decoded);
        }
        Ok(request)
    }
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
        && (content
            .as_str()
            .is_some_and(|s| s.len() > crate::payload::CHUNK)
            || content.as_array().is_some_and(|a| {
                a.iter().any(|part| {
                    part.get("text")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.len() > crate::payload::CHUNK)
                })
            }))
}

pub(super) fn pack_user_text(
    mut input: Vec<Value>,
    from: Arc<crate::payload::Payload>,
) -> std::io::Result<(Vec<Value>, Arc<crate::payload::Payload>, usize)> {
    use std::io::Write;
    let storage = Arc::new(crate::payload::Payload::default());
    storage.inherit(&from);
    let mut saved = 0;
    let mut pack = |text: &mut String| -> std::io::Result<()> {
        if text.len() > crate::payload::CHUNK {
            let mut file = crate::payload::SpoolWriter::new()?;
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
    payload: Arc<crate::payload::Payload>,
) -> std::io::Result<T> {
    tokio::task::spawn_blocking(move || -> std::io::Result<T> {
        let mut bytes = Vec::new();
        crate::payload::write_json(&mut bytes, &value, Some(&payload))?;
        serde_json::from_slice(&bytes).map_err(std::io::Error::other)
    })
    .await
    .map_err(std::io::Error::other)?
}

impl ItemHistory {
    pub(super) async fn try_assemble_fast(
        &mut self,
        limits: &ResponsesWebsocketLimits,
        controls: &mut Map<String, Value>,
        incoming: Vec<Value>,
    ) -> Result<Result<(Snapshot, WsUrpPrefix, DecodedSlot), Vec<Value>>, WsError> {
        let eligible = self.external == 0
            && !self.controls_have_spools
            && self.items >= 8
            && !controls.contains_key("previous_response_id")
            && !incoming.iter().any(large_text);
        if !eligible {
            return Ok(Err(incoming));
        }
        let prior_spine = self.spine.clone();
        let prior_items = self.items;
        let ctrl_saved =
            super::lane::measure_spooled_extra(self.payload.clone(), controls.values()).await;
        self.controls_have_spools = ctrl_saved > 0;
        self.extend(&incoming).await?;
        controls.remove("stream");
        let bytes = serde_json::to_vec(&controls).map_err(|_| WsError::history_limit())?;
        let fields = if controls.is_empty() {
            0
        } else {
            bytes.len() - 1
        };
        let size = fields + ctrl_saved + r#"{"stream":true,"input":}"#.len() + self.logical_bytes();
        if size > limits.history_max_bytes {
            return Err(WsError::history_limit());
        }
        let saved = save_ws_snapshot(bytes).map_err(|_| WsError::history_limit())?;
        controls.insert("input".into(), Value::Array(incoming));
        controls.insert("stream".into(), Value::Bool(true));
        let slot = DecodedSlot::default();
        let prefix = WsUrpPrefix {
            full_spine: self.spine.clone(),
            prior_spine,
            prior_items,
            decoded: self.decoded.clone(),
            slot: slot.clone(),
        };
        Ok(Ok((saved, prefix, slot)))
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
        self.prepare_external(items.iter().any(crate::payload::contains_spool_marker))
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
