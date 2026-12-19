use super::*;

// Forks copy only a bounded list of handles. Materialize the parent once for
// URP; do not clone, re-serialize or re-spool it for every appended item.
#[derive(Clone, Default)]
pub(super) struct Transcript {
    pub(super) parts: Vec<Snapshot>,
    pub(super) items: usize,
    pub(super) bytes: usize,
    pub(super) external: usize,
    pub(super) literal: bool,
    pub(super) controls_have_spools: bool,
    pub(super) parent_calls: Option<crate::keyed_hash::Digest>,
    pub(super) resource_bindings: HashMap<String, urp::MediaResource>,
    pub(super) payload: Arc<crate::payload::Payload>,
    /// An upstream response unknown to this connection that `parts` continue.
    /// `None` means `parts` hold the complete input.
    pub(super) external_parent: Option<String>,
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
    /// Logical expanded JSON byte size of the transcript (including disk-spooled
    /// `external` bytes) used for protocol history limits.
    pub(super) fn logical_bytes(&self) -> usize {
        self.bytes.max(2).saturating_add(self.external)
    }

    /// Unshared heap overhead owned directly by this `Transcript` (excluding
    /// `Arc`-shared `Snapshot` bodies and `Payload` metadata).
    pub(super) fn own_resident_bytes(&self) -> usize {
        self.parts
            .capacity()
            .saturating_mul(size_of::<Snapshot>())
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
        let bytes = serde_json::to_vec(values).map_err(|_| WsError::history_limit())?;
        self.push(values.len(), bytes)
    }

    pub(super) fn push(&mut self, count: usize, bytes: Vec<u8>) -> Result<(), WsError> {
        if count == 0 {
            return Ok(());
        }
        if self.items == 0 {
            self.bytes = bytes.len();
        } else {
            self.bytes += bytes.len() - 1;
        }
        self.items += count;
        let part = save_ws_snapshot(bytes).map_err(|_| WsError::history_limit())?;
        crate::payload::push_merged(&mut self.parts, part, save_ws_snapshot)
            .map_err(|_| WsError::history_limit())
    }

    pub(super) async fn load(&self) -> Result<Vec<Value>, WsError> {
        let mut parts = self.parts.iter();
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
