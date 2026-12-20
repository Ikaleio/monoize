use super::*;
use crate::urp_spine::{ChunkedSpine, EncodedItems};

// Forks copy only a bounded list of handles. Materialize the parent once for
// URP; do not clone, re-serialize or re-spool it for every appended item.
#[derive(Clone, Default)]
pub(super) struct Transcript {
    pub(super) spine: ChunkedSpine,
    pub(super) items: usize,
    pub(super) bytes: usize,
    pub(super) external: usize,
    pub(super) literal: bool,
    pub(super) has_envelope_reasoning: bool,
    pub(super) controls_have_spools: bool,
    pub(super) parent_calls: Option<crate::keyed_hash::Digest>,
    pub(super) resource_bindings: HashMap<String, urp::MediaResource>,
    pub(super) payload: Arc<crate::payload::Payload>,
    /// An upstream response unknown to this connection that the spine continues.
    pub(super) external_parent: Option<String>,
    /// Incremental URP decode prefix `(decoded_item_count, decoded_nodes)` so
    /// downstream WebSocket turns skip $O(N)$ `Snapshot::load` + URP re-decoding.
    pub(super) urp_cache: Option<DecodedUrpPrefix>,
}

pub(super) type DecodedUrpPrefix = (usize, Arc<[urp::Node]>);
pub(super) type UpdatedUrpSlot = Arc<std::sync::Mutex<Option<DecodedUrpPrefix>>>;

pub(crate) struct WsUrpPrefix {
    full_spine: ChunkedSpine,
    prior_spine: ChunkedSpine,
    prior_items: usize,
    cached: Option<DecodedUrpPrefix>,
    updated: UpdatedUrpSlot,
}

impl WsUrpPrefix {
    pub(super) fn new(
        full_spine: ChunkedSpine,
        prior_spine: ChunkedSpine,
        prior_items: usize,
        cached: Option<DecodedUrpPrefix>,
    ) -> (Self, UpdatedUrpSlot) {
        let updated = Arc::new(std::sync::Mutex::new(None));
        (
            Self {
                full_spine,
                prior_spine,
                prior_items,
                cached,
                updated: updated.clone(),
            },
            updated,
        )
    }

    pub(in crate::handlers) async fn full_input(&self, tail_body: &Value) -> AppResult<Value> {
        let items = self.full_spine.load_from(0).await.map_err(|_| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "unable to load WebSocket transcript",
            )
        })?;
        let mut full = tail_body.clone();
        full["input"] = Value::Array(items);
        Ok(full)
    }

    pub(in crate::handlers) async fn decode(
        self,
        mut tail_body: Value,
    ) -> AppResult<urp::UrpRequest> {
        let protocol = DownstreamProtocol::Responses;
        let stable_target = self.prior_items.saturating_sub(3);
        let (cached_items, prior_nodes) = match &self.cached {
            Some((n, nodes)) if *n <= stable_target => (*n, nodes.as_ref()),
            _ => (0, &[][..]),
        };
        let mut unsealed = self
            .prior_spine
            .load_from(cached_items)
            .await
            .map_err(|_| {
                AppError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "unable to load WebSocket transcript tail",
                )
            })?;
        let newly_stable_count = stable_target.saturating_sub(cached_items);
        let newly_stable_nodes = if newly_stable_count > 0 && newly_stable_count <= unsealed.len() {
            let rem = unsealed.split_off(newly_stable_count);
            let stable_items = std::mem::replace(&mut unsealed, rem);
            let mut delta = json!({"model": tail_body["model"]});
            delta["input"] = Value::Array(stable_items);
            decode_urp_body_owned(protocol, delta)?.input
        } else {
            Vec::new()
        };
        if let Some(Value::Array(incoming)) = tail_body.get_mut("input") {
            let incoming_tail = std::mem::take(incoming);
            unsealed.extend(incoming_tail);
            *incoming = unsealed;
        }
        let mut req = decode_urp_body_owned(protocol, tail_body)?;
        let at = req
            .input
            .iter()
            .take_while(|n| n.is_responses_instruction())
            .count();
        let count = prior_nodes.len() + newly_stable_nodes.len();
        req.input.splice(
            at..at,
            prior_nodes.iter().cloned().chain(newly_stable_nodes),
        );
        if stable_target > 0 {
            let next_arc: Arc<[urp::Node]> = if count == prior_nodes.len()
                && let Some((_, arc)) = self.cached
            {
                arc
            } else {
                Arc::from(&req.input[at..at + count])
            };
            if let Ok(mut guard) = self.updated.lock() {
                *guard = Some((stable_target, next_arc));
            }
        }
        Ok(req)
    }
}

/// Collects every `file_id` and private media URL inside Responses JSON items
/// so WS `Transcript` and `item_reference` preserve verified credential scopes (P1 #3).
pub(super) fn collect_media_resource_keys(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_media_resource_keys(item, out);
            }
        }
        Value::Object(map) => {
            for (key, val) in map {
                match (key.as_str(), val) {
                    ("file_id", Value::String(id)) if !id.is_empty() => {
                        out.push(id.clone());
                    }
                    ("file_url" | "image_url" | "url", Value::String(url))
                        if urp::media::resource_for_url(url).is_some() =>
                    {
                        out.push(url.clone());
                    }
                    _ => collect_media_resource_keys(val, out),
                }
            }
        }
        _ => {}
    }
}

pub(super) fn merge_resource_binding(
    bindings: &mut HashMap<String, urp::MediaResource>,
    key: String,
    scope: &urp::MediaResource,
) -> Result<(), WsError> {
    if let Some(existing) = bindings.get(&key) {
        if !urp::media::resource_matches_scope(existing, scope) {
            return Err(WsError::new(
                400,
                "incompatible_file_reference",
                "The file reference cannot be used with this provider or credential scope.",
                Some("input"),
            ));
        }
        return Ok(());
    }
    bindings.insert(key, scope.clone());
    Ok(())
}

fn media_resource_heap_bytes(resource: &urp::MediaResource) -> usize {
    resource
        .provider_id
        .as_ref()
        .map_or(0, String::capacity)
        .saturating_add(resource.channel_id.as_ref().map_or(0, String::capacity))
        .saturating_add(
            resource
                .credential_scope
                .as_ref()
                .map_or(0, String::capacity),
        )
}

pub(super) fn resource_bindings_resident_bytes(
    bindings: &HashMap<String, urp::MediaResource>,
) -> usize {
    if bindings.is_empty() {
        return 0;
    }
    let table_bytes = bindings
        .capacity()
        .saturating_mul(size_of::<(String, urp::MediaResource)>().saturating_add(1));
    bindings.iter().fold(table_bytes, |acc, (key, resource)| {
        acc.saturating_add(key.capacity())
            .saturating_add(media_resource_heap_bytes(resource))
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

impl Transcript {
    pub(super) async fn try_assemble_fast(
        &mut self,
        limits: &ResponsesWebsocketLimits,
        controls: &mut Map<String, Value>,
        incoming: Vec<Value>,
    ) -> Result<Result<(Snapshot, WsUrpPrefix, UpdatedUrpSlot), Vec<Value>>, WsError> {
        let eligible = self.external == 0
            && !self.controls_have_spools
            && !self.has_envelope_reasoning
            && self.items >= 8
            && !controls.contains_key("previous_response_id")
            && !incoming
                .iter()
                .any(|item| large_text(item) || crate::urp_spine::is_envelope_reasoning_item(item));
        if !eligible {
            return Ok(Err(incoming));
        }
        let prior_spine = self.spine.clone();
        let prior_items = self.items;
        let prior_cached = self.urp_cache.clone();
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
        let (prefix, slot) =
            WsUrpPrefix::new(self.spine.clone(), prior_spine, prior_items, prior_cached);
        Ok(Ok((saved, prefix, slot)))
    }

    /// Logical expanded JSON byte size of the transcript (including disk-spooled
    /// `external` bytes) used for protocol history limits.
    pub(super) fn logical_bytes(&self) -> usize {
        self.bytes.max(2).saturating_add(self.external)
    }

    /// Unshared heap overhead owned directly by this `Transcript` (excluding
    /// `Arc`-shared `Snapshot` bodies and `Payload` metadata).
    pub(super) fn own_resident_bytes(&self) -> usize {
        self.spine
            .own_resident_bytes()
            .saturating_add(resource_bindings_resident_bytes(&self.resource_bindings))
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
            self.urp_cache = None;
            if self.external > 0 {
                let values = self.expanded().await?;
                *self = Self {
                    resource_bindings: std::mem::take(&mut self.resource_bindings),
                    parent_calls: self.parent_calls,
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
        if items.has_envelope_reasoning() {
            self.has_envelope_reasoning = true;
            self.urp_cache = None;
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
