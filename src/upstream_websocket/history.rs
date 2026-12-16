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
    params: Digest,
}

/// A completed generation is the only source of an inferred parent. The
/// alternative form covers clients that echo plain assistant text without its
/// server-issued message ID; a supplied ID must still match exactly.
#[derive(Clone, Copy)]
pub(super) struct Tip {
    params: Digest,
    complete: Mark,
    text_only: Option<Mark>,
}

pub(crate) struct History {
    pub(super) basis: Basis,
    prefixes: Vec<Digest>,
    _memory: tokio::sync::SemaphorePermit<'static>,
}

impl History {
    /// Computes the original compact JSON size and the history index together.
    pub(crate) fn measure(body: &Value) -> (usize, Option<Self>) {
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
        // Count braces, array brackets, separators and key names exactly as
        // serde_json does. Only input is omitted from the controls signature.
        let input_bytes = writer.get_ref().bytes - items.len() * 32;
        writer.get_mut().bytes = 0;
        let object = body.as_object().expect("object with input");
        for (key, value) in object {
            serde_json::to_writer(&mut writer, key).expect("JSON key");
            writer.write_all(b":").unwrap();
            if key != "input" {
                serde_json::to_writer(&mut writer, value).expect("JSON control");
            }
            writer.write_all(b",").unwrap();
        }
        writer.flush().unwrap();
        // The controls counter includes one trailing comma in place of a brace.
        let size = writer.get_ref().bytes + input_bytes + items.len().saturating_sub(1) + 3;
        let basis = Basis {
            input: Mark {
                len: items.len(),
                hash,
            },
            params: writer.get_mut().finish(),
        };
        metrics::histogram!("monoize_responses_prefix_seconds")
            .record(started.elapsed().as_secs_f64());
        (
            size,
            Some(Self {
                basis,
                prefixes,
                _memory: memory,
            }),
        )
    }

    pub(super) fn contains(&self, mark: Mark) -> bool {
        self.prefixes.get(mark.len) == Some(&mark.hash)
    }

    pub(super) fn tail(&self, tip: Tip) -> Option<usize> {
        if self.basis.params != tip.params
            || tip.complete.len == 0
            || self.basis.input.len <= tip.complete.len
        {
            return None;
        }
        (self.contains(tip.complete) || tip.text_only.is_some_and(|m| self.contains(m)))
            .then_some(tip.complete.len)
    }
}

impl Basis {
    pub(super) fn completed(self, items: &mut [Value]) -> Option<Tip> {
        if items.is_empty() || self.input.len + items.len() > MAX_MARKS {
            return None;
        }
        let mut writer = io::BufWriter::with_capacity(4096, Sink::new());
        let mut complete = self.input;
        let mut text_only = None;
        let plain = items.len() == 1;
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
            let parent = complete.hash;
            complete.hash = extend(&mut writer, parent, item);
            complete.len += 1;
            if plain
                && item.get("type").and_then(Value::as_str) == Some("message")
                && item.get("role").and_then(Value::as_str) == Some("assistant")
                && item.as_object_mut()?.remove("id").is_some()
            {
                text_only = Some(Mark {
                    len: complete.len,
                    hash: extend(&mut writer, parent, item),
                });
            }
        }
        Some(Tip {
            params: self.params,
            complete,
            text_only,
        })
    }
}
