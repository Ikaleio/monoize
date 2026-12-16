use super::*;
use ring::digest::{Context as Sha, SHA256};
use std::io::Write;

pub(super) type Digest = [u8; 32];
static INDEX_BYTES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(super) fn reserve(bytes: usize) -> Option<super::ByteCharge> {
    super::ByteCharge::reserve(
        &INDEX_BYTES,
        bytes,
        crate::runtime_settings::current().responses_ws_prefix_index_max_bytes,
    )
}

struct Sink {
    hash: Sha,
    bytes: usize,
}

impl Sink {
    fn new() -> Self {
        Self {
            hash: Sha::new(&SHA256),
            bytes: 0,
        }
    }

    fn finish(&mut self) -> Digest {
        let hash = std::mem::replace(&mut self.hash, Sha::new(&SHA256));
        hash.finish().as_ref().try_into().expect("SHA-256 size")
    }
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes += buf.len();
        self.hash.update(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn digest(value: &impl serde::Serialize) -> Digest {
    let mut sink = Sink::new();
    serde_json::to_writer(&mut sink, value).expect("JSON digest");
    sink.finish()
}

fn extend(writer: &mut io::BufWriter<Sink>, head: Digest, item: &Value) -> Digest {
    writer.write_all(&head).expect("digest prefix");
    serde_json::to_writer(&mut *writer, item).expect("JSON item");
    writer.flush().expect("digest item");
    writer.get_mut().finish()
}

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
        use std::collections::HashSet;
        let mut members = Vec::new();
        let mut names = HashSet::new();
        for item in body
            .get("tools")
            .map_or(Some(&[][..]), |v| v.as_array().map(Vec::as_slice))?
        {
            let (namespace, tools) = if item["type"] == "namespace" {
                let mut header = item.as_object()?.clone();
                header.remove("tools");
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
}

pub(crate) struct History {
    pub(super) basis: Basis,
    reset: bool,
    prefixes: Vec<Digest>,
    _memory: super::ByteCharge,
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
        let mut writer = io::BufWriter::with_capacity(4096, Sink::new());
        let mut prefixes = Vec::with_capacity(items.len() + 1);
        let mut hash = [0; 32];
        prefixes.push(hash);
        for item in items {
            hash = extend(&mut writer, hash, item);
            prefixes.push(hash);
        }
        // Measure every field, but only bind automatic reuse to stateful
        // controls and unknown extensions. Turn settings are sent again.
        let input_bytes = writer.get_ref().bytes - items.len() * 32;
        if let Some(metadata) = metadata {
            writer.write_all(&metadata).expect("metadata hash");
        }
        let object = body.as_object().expect("object with input");
        let tools = if dialect == ResponsesDialect::Standard {
            Tools::collect(body)
        } else {
            None
        };
        let mut size = input_bytes + items.len().saturating_sub(1) + 3;
        for (key, value) in object {
            size += crate::upstream::counted_json_len(key).expect("JSON key") + 2;
            if key == "input" {
                continue;
            }
            size += crate::upstream::serialized_json_len(value);
            if key == "client_metadata" && value.is_object() {
                if let Some(stable) = stable_client_metadata(value) {
                    serde_json::to_writer(&mut writer, &(key, stable)).unwrap();
                }
                continue;
            }
            let per_turn = key == "previous_response_id"
                || (key == "tools" && tools.is_some())
                || (dialect == ResponsesDialect::Standard
                    && matches!(
                        key.as_str(),
                        "tool_choice"
                            | "parallel_tool_calls"
                            | "service_tier"
                            | "prompt_cache_key"
                            | "prompt_cache_retention"
                            | "temperature"
                            | "top_p"
                            | "max_output_tokens"
                            | "metadata"
                    ));
            if per_turn {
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
                serde_json::to_writer(&mut writer, &(key, state)).unwrap();
            } else {
                serde_json::to_writer(&mut writer, &(key, value)).unwrap();
            }
        }
        writer.flush().unwrap();
        let basis = Basis {
            input: Mark {
                len: items.len(),
                hash,
            },
            compatibility: writer.get_mut().finish(),
            tools,
        };
        metrics::histogram!("monoize_responses_prefix_seconds")
            .record(started.elapsed().as_secs_f64());
        (
            size,
            Some(Self {
                basis,
                reset: body.get("previous_response_id") == Some(&Value::Null),
                prefixes,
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
        self.compatible(checkpoint.compatibility, checkpoint.tools.as_deref())
            && self.contains(checkpoint.input)
    }

    pub(super) fn tail(&self, tip: &Tip) -> Option<usize> {
        if !self.compatible(tip.compatibility, tip.tools.as_deref())
            || tip.complete.len == 0
            || self.basis.input.len <= tip.complete.len
        {
            return None;
        }
        (self.contains(tip.complete) || self.contains(tip.echo) || self.contains(tip.compact))
            .then_some(tip.complete.len)
    }
}

impl Basis {
    pub(super) fn completed(self, items: &mut [Value], http: bool) -> Option<Tip> {
        if items.is_empty()
            || self.input.len + items.len()
                > crate::runtime_settings::current().responses_ws_history_max_items
        {
            return None;
        }
        let mut writer = io::BufWriter::with_capacity(4096, Sink::new());
        let mut complete = self.input;
        let mut echo = self.input;
        let mut compact = self.input;
        for item in items {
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
            if http {
                crate::payload::mark_spooled_echo(item);
            }
            complete.hash = extend(&mut writer, complete.hash, item);
            complete.len += 1;
            let kind = item.get("type").and_then(Value::as_str)?;
            let reasoning = kind == "reasoning" && item["encrypted_content"].is_string();
            let call =
                matches!(kind, "function_call" | "custom_tool_call") && item["call_id"].is_string();
            if reasoning || call || (kind == "message" && item["role"] == "assistant") {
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
            echo.hash = extend(&mut writer, echo.hash, item);
            echo.len += 1;
            if call || item["role"] == "assistant" {
                remove_turn_metadata(item.as_object_mut()?);
            }
            compact.hash = extend(&mut writer, compact.hash, item);
            compact.len += 1;
        }
        Some(Tip {
            compatibility: self.compatibility,
            tools: self.tools,
            complete,
            echo,
            compact,
        })
    }
}

fn remove_turn_metadata(fields: &mut serde_json::Map<String, Value>) {
    if fields
        .get("metadata")
        .and_then(Value::as_object)
        .is_some_and(|meta| meta.len() == 1 && meta.contains_key("turn_id"))
    {
        fields.remove("metadata");
    }
}
