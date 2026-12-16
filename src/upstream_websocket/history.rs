use super::*;
use ring::digest::{Context as Sha, SHA256};
use std::io::Write;

pub(super) type Digest = [u8; 32];
const MAX_MARKS: usize = 8192;
static INDEX_BUDGET: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(32 << 20);

pub(super) fn reserve(bytes: usize) -> Option<tokio::sync::SemaphorePermit<'static>> {
    INDEX_BUDGET.try_acquire_many(bytes.try_into().ok()?).ok()
}

/// The size pass already visits every byte. No serialized input or per-item
/// index outlives dispatch, even when the connection is retained for minutes.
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

#[derive(Clone, Copy)]
pub(super) struct Basis {
    pub input: Mark,
    compatibility: Digest,
}

/// Hash the input exactly, with separate marks for supported output echoes.
/// The client can omit response bookkeeping but cannot substitute other IDs.
#[derive(Clone, Copy)]
pub(super) struct Tip {
    compatibility: Digest,
    complete: Mark,
    echo: Mark,
    compact: Mark,
}

pub(crate) struct History {
    pub(super) basis: Basis,
    reset: bool,
    prefixes: Vec<Digest>,
    _memory: tokio::sync::SemaphorePermit<'static>,
}

impl History {
    /// Computes the original compact JSON size and the history index together.
    pub(crate) fn measure(body: &Value, dialect: ResponsesDialect) -> (usize, Option<Self>) {
        let Some(items) = body
            .get("input")
            .and_then(Value::as_array)
            .filter(|a| a.len() <= MAX_MARKS)
        else {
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
        let object = body.as_object().expect("object with input");
        let mut size = input_bytes + items.len().saturating_sub(1) + 3;
        for (key, value) in object {
            size += crate::upstream::counted_json_len(key).expect("JSON key") + 2;
            if key == "input" {
                continue;
            }
            size += crate::upstream::serialized_json_len(value);
            let per_turn = key == "previous_response_id"
                || (dialect == ResponsesDialect::Standard
                    && matches!(
                        key.as_str(),
                        "instructions"
                            | "tool_choice"
                            | "parallel_tool_calls"
                            | "temperature"
                            | "top_p"
                            | "max_output_tokens"
                            | "service_tier"
                            | "prompt_cache_key"
                            | "prompt_cache_retention"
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

    pub(super) fn tail(&self, tip: Tip) -> Option<usize> {
        if self.reset
            || self.basis.compatibility != tip.compatibility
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
        if items.is_empty() || self.input.len + items.len() > MAX_MARKS {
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
