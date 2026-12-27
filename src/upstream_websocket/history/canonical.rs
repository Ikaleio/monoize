use super::*;
use crate::payload::{Payload, write_json_sorted};
use std::io::Read;

type Writer = io::BufWriter<Sink>;

#[derive(Clone, Copy)]
pub(super) struct Item {
    pub hash: Digest,
    pub plain: Digest,
    pub phase: Option<Digest>,
    pub reasoning: bool,
}

pub(super) fn kind(item: &Value) -> Option<&str> {
    match item.get("type") {
        Some(value) => value.as_str(),
        None => item.get("role").map(|_| "message"),
    }
}

pub(super) fn is_model_output(item: &Value) -> bool {
    match kind(item) {
        Some("message") => item["role"] == "assistant",
        Some(kind) => kind == "reasoning" || kind.ends_with("_call"),
        None => false,
    }
}

/// Clients move cache breakpoints to their newest item on every turn, so an
/// already sent part loses its marker without a change in content.
const BREAKPOINT: &str = "prompt_cache_breakpoint";

fn bookkeeping(key: &str) -> bool {
    matches!(
        key,
        "status"
            | "internal_chat_message_metadata_passthrough"
            | "created_by"
            | "logprobs"
            | BREAKPOINT
    )
}

fn server_id(kind: &str) -> bool {
    matches!(
        kind,
        "message"
            | "reasoning"
            | "function_call"
            | "custom_tool_call"
            | "function_call_output"
            | "custom_tool_call_output"
            | "local_shell_call"
            | "shell_call"
            | "apply_patch_call"
    )
}

fn skip_field(kind: &str, role: &str, key: &str, value: &Value) -> bool {
    if bookkeeping(key)
        || (key == "id" && server_id(kind))
        || (kind == "message" && key == "annotations")
    {
        return true;
    }
    if key == "metadata" {
        return kind == "reasoning"
            || kind.ends_with("_call")
            || kind.ends_with("_call_output")
            || (kind == "message"
                && (role == "assistant"
                    || (matches!(role, "user" | "system" | "developer")
                        && value
                            .as_object()
                            .is_some_and(|m| m.keys().all(|k| k == "turn_id")))));
    }
    if kind == "message" && key == "phase" {
        return value == "analysis" || value == "" || value.is_null();
    }
    if kind != "reasoning" {
        return false;
    }
    match key {
        "source" | "started_at" | "duration" | "text" => true,
        "summary" | "content" => value.is_null() || value.as_array().is_some_and(Vec::is_empty),
        "encrypted_content" => value.is_null() || value == "",
        _ => false,
    }
}

fn text_part(value: &Value) -> bool {
    matches!(
        value.get("type").and_then(Value::as_str),
        Some("input_text" | "output_text" | "text")
    )
}

fn skip_text_field(key: &str, value: &Value) -> bool {
    bookkeeping(key)
        || (key == "phase" && (value == "analysis" || value == "" || value.is_null()))
        || (key == "annotations"
            && (value.is_null() || value.as_array().is_some_and(Vec::is_empty)))
}

fn plain_text(part: &Value) -> Option<&Value> {
    if !text_part(part) || !part.get("text")?.is_string() {
        return None;
    }
    part.as_object()?
        .iter()
        .all(|(key, v)| matches!(key.as_str(), "type" | "text") || skip_text_field(key, v))
        .then(|| &part["text"])
}

fn blank(value: &Value) -> bool {
    if value.is_null() || value.as_array().is_some_and(Vec::is_empty) {
        return true;
    }
    let Some(text) = value.as_str() else {
        return false;
    };
    if !crate::payload::has_large_text(text) {
        return text.trim().is_empty();
    }
    let Ok(mut reader) = crate::payload::text_reader(text) else {
        return false;
    };
    let mut buf = [0; 4096];
    let mut pending = 0;
    loop {
        let Ok(read) = reader.read(&mut buf[pending..]) else {
            return false;
        };
        if read == 0 {
            return pending == 0;
        }
        let end = pending + read;
        // A UTF-8 whitespace character can span adjacent disk ranges.
        let valid = match std::str::from_utf8(&buf[..end]) {
            Ok(s) => s,
            Err(e) if e.error_len().is_none() => {
                std::str::from_utf8(&buf[..e.valid_up_to()]).unwrap()
            }
            Err(_) => return false,
        };
        if !valid.trim().is_empty() {
            return false;
        }
        let start = valid.len();
        pending = end - start;
        buf.copy_within(start..end, 0);
    }
}

fn blank_commentary(item: &Value) -> bool {
    let Some(fields) = item.as_object() else {
        return false;
    };
    fields.iter().all(|(key, value)| match key.as_str() {
        "type" | "role" | "phase" => true,
        "content" => {
            blank(value)
                || value.as_array().is_some_and(|parts| {
                    parts.iter().all(|part| plain_text(part).is_some_and(blank))
                })
        }
        "text" | "refusal" | "tool_calls" | "tools" | "function_call" => blank(value),
        _ => skip_field("message", "assistant", key, value),
    })
}

fn write_content(
    out: &mut Writer,
    value: &Value,
    payload: Option<&Payload>,
    shell: bool,
) -> io::Result<()> {
    let Some(parts) = value.as_array() else {
        return write_json_sorted(out, value, payload);
    };
    if !shell
        && let [part] = parts.as_slice()
        && let Some(text) = plain_text(part)
    {
        return write_json_sorted(out, text, payload);
    }
    out.write_all(b"[")?;
    for (i, part) in parts.iter().enumerate() {
        if i != 0 {
            out.write_all(b",")?;
        }
        if let Some(fields) = part.as_object() {
            let text = !shell && text_part(part);
            let tag = Value::String("text".into());
            let mut entries: Vec<_> = fields
                .iter()
                .filter(|(k, v)| {
                    if shell {
                        *k != "created_by"
                    } else if text {
                        !skip_text_field(k, v)
                    } else {
                        *k != BREAKPOINT
                    }
                })
                .map(|(k, v)| (k, if text && k == "type" { &tag } else { v }))
                .collect();
            entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
            write_sorted_entries(out, entries, payload)?;
        } else {
            write_json_sorted(out, part, payload)?;
        }
    }
    out.write_all(b"]")
}

/// With arbitrary_precision, parsing preserves number spellings. Duplicate
/// keys collapse in Value, but their unquoted colons remain in the source.
fn canonical_arguments(value: &Value) -> Option<String> {
    let args = value.as_str()?;
    if args.len() > 256 * 1024 || crate::payload::has_large_text(args) {
        return None;
    }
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
    write_json_sorted(&mut sorted, &parsed, None).ok()?;
    String::from_utf8(sorted).ok()
}

fn field_count(value: &Value) -> usize {
    match value {
        Value::Array(a) => a.iter().map(field_count).sum(),
        Value::Object(obj) => obj.len() + obj.values().map(field_count).sum::<usize>(),
        _ => 0,
    }
}

fn write_field(
    out: &mut Writer,
    kind: &str,
    key: &str,
    value: &Value,
    payload: Option<&Payload>,
) -> io::Result<()> {
    match (kind, key) {
        ("message", "content") | ("function_call_output" | "custom_tool_call_output", "output") => {
            write_content(out, value, payload, false)
        }
        ("shell_call_output", "output") => write_content(out, value, payload, true),
        ("function_call", "arguments") if let Some(args) = canonical_arguments(value) => {
            serde_json::to_writer(out, &args)?;
            Ok(())
        }
        _ => write_json_sorted(out, value, payload),
    }
}

/// Encode the effective type first, then sorted semantic fields. A call
/// signature omits only call_id so an echoed fc_ alias can be checked separately.
fn object_hash(
    out: &mut Writer,
    item: &Value,
    payload: Option<&Payload>,
    call_signature: bool,
) -> Option<Item> {
    let fields = item.as_object()?;
    let kind = kind(item).unwrap_or_default();
    let role = item.get("role").and_then(Value::as_str).unwrap_or_default();
    let assistant = kind == "message" && role == "assistant";
    if assistant && blank_commentary(item) {
        return None;
    }
    let mut phase = None;
    let mut entries = Vec::with_capacity(fields.len());
    for (key, value) in fields {
        if key == "type"
            || (call_signature && key == "call_id")
            || skip_field(kind, role, key, value)
        {
            continue;
        }
        if assistant && key == "phase" {
            phase = Some(sorted_digest(|sink| {
                write_json_sorted(sink, value, payload)
            }));
        } else {
            entries.push((key, value));
        }
    }
    let reasoning = kind == "reasoning";
    if reasoning && entries.is_empty() {
        return None;
    }
    entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
    if kind == "message" {
        out.write_all(br#""message""#).expect("message type");
    } else {
        write_json_sorted(out, &item["type"], payload).expect("item type");
    }
    for (key, value) in entries {
        serde_json::to_writer(&mut *out, key).expect("item key");
        write_field(out, kind, key, value, payload).expect("semantic field");
    }
    out.flush().expect("semantic item");
    let plain = out.get_mut().finish();
    let hash = phase.map_or(plain, |phase| combine_mark_hash(plain, phase));
    Some(Item {
        hash,
        plain,
        phase,
        reasoning,
    })
}

pub(super) fn project(
    out: &mut Writer,
    item: &Value,
    payload: Option<&Payload>,
    strict: Digest,
) -> Option<Item> {
    if item.is_object() {
        object_hash(out, item, payload, false)
    } else {
        Some(Item {
            hash: strict,
            plain: strict,
            phase: None,
            reasoning: false,
        })
    }
}

pub(super) fn call_signature(
    out: &mut Writer,
    item: &Value,
    payload: Option<&Payload>,
) -> Option<Digest> {
    Some(object_hash(out, item, payload, true)?.hash)
}
