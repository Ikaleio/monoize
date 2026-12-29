//! Only edits with an exact turn/call threshold are portable. Token thresholds, including
//! the default tool trigger, remain native and become reported losses on other protocols.

use super::request::COMPACT_EDIT;
use crate::urp::{
    Compact, ContextEdit, Layout, Reader, Slot, ThinkingHistory,
    codec::value::{Object, Put, boolean, exactly, strings, unsigned},
};
use serde_json::{Value, json};

const THINKING: &str = "clear_thinking_20251015";
const TOOLS: &str = "clear_tool_uses_20250919";

fn count(item: &Value, unit: &str) -> bool {
    item.get("type").is_some_and(|v| v == unit) && item.get("value").is_some_and(Value::is_u64)
}

fn take_count(edit: &mut Reader, key: &str, unit: &str) -> Option<u64> {
    edit.object(key, |count| {
        let _ = count.take("type", exactly(unit));
        count.take("value", unsigned)
    })
    .flatten()
}

pub(super) fn read(value: Value) -> Result<(ContextEdit, Slot), Value> {
    let Value::Object(object) = value else {
        return Err(value);
    };
    let keep = object.get("keep");
    let thinking = object.get("type").is_some_and(|v| v == THINKING)
        && keep.is_none_or(|v| v == "all" || count(v, "thinking_turns"));
    let tools = object.get("type").is_some_and(|v| v == TOOLS)
        && object.get("trigger").is_some_and(|v| count(v, "tool_uses"))
        && keep.is_none_or(|v| count(v, "tool_uses"))
        && object.keys().all(|key| {
            matches!(
                key.as_str(),
                "type" | "trigger" | "keep" | "exclude_tools" | "clear_tool_inputs"
            )
        })
        && object.get("exclude_tools").is_none_or(|v| {
            v.as_array()
                .is_some_and(|items| items.iter().all(Value::is_string))
        })
        && object
            .get("clear_tool_inputs")
            .is_none_or(Value::is_boolean);
    if !thinking && !tools {
        return Err(Value::Object(object));
    }
    let mut edit = Reader::new(object);
    let action = if thinking {
        let _ = edit.take("type", exactly(THINKING));
        let keep = if edit.take("keep", exactly("all")).is_some() {
            Some(ThinkingHistory::All)
        } else {
            take_count(&mut edit, "keep", "thinking_turns").map(ThinkingHistory::Turns)
        };
        ContextEdit::ClearThinking { keep }
    } else {
        let _ = edit.take("type", exactly(TOOLS));
        ContextEdit::ClearTools {
            after_calls: take_count(&mut edit, "trigger", "tool_uses").expect("validated trigger"),
            keep: take_count(&mut edit, "keep", "tool_uses"),
            clear_inputs: edit.take("clear_tool_inputs", boolean),
            exclude: edit.take_spelled("exclude_tools", strings),
        }
    };
    Ok((action, Slot::Object(edit.finish())))
}

fn native(edit: ContextEdit) -> Value {
    let mut object = Object::new();
    match edit {
        ContextEdit::ClearThinking { keep } => {
            object.put("type", THINKING);
            object.put_some(
                "keep",
                keep.map(|keep| match keep {
                    ThinkingHistory::All => Value::from("all"),
                    ThinkingHistory::Turns(n) => json!({"type":"thinking_turns", "value":n}),
                }),
            );
        }
        ContextEdit::ClearTools {
            after_calls,
            keep,
            clear_inputs,
            exclude,
        } => {
            let calls = |n| json!({"type":"tool_uses", "value":n});
            object.put("type", TOOLS);
            object.put("trigger", calls(after_calls));
            object.put_some("keep", keep.map(calls));
            object.put_some("clear_tool_inputs", clear_inputs);
            object.put_some("exclude_tools", exclude);
        }
    }
    Value::Object(object)
}

pub(super) fn write(
    compaction: Option<Compact>,
    edits: Vec<ContextEdit>,
    layout: &Layout,
    object: &mut Object,
) {
    let mut written: Vec<_> = edits.into_iter().map(native).collect();
    match compaction {
        Some(Compact::Window) => object.put("compaction", json!({"type":"summarize"})),
        Some(Compact::Now { instructions }) => {
            let mut request = Object::new();
            request.put("type", "summarize");
            request.put_some("instructions", instructions);
            object.put("compaction", request);
        }
        Some(Compact::At { input_tokens }) => {
            let mut edit = Object::new();
            edit.put("type", COMPACT_EDIT);
            let trigger = input_tokens.map(|n| json!({"type": "input_tokens", "value": n}));
            edit.put_some("trigger", trigger);
            let slots = layout
                .nested("context_management")
                .and_then(|l| l.get("edits"));
            let index = match slots {
                Some(Slot::List(slots)) => slots
                    .iter()
                    .filter_map(|slot| match slot {
                        Slot::Object(layout) => Some(layout),
                        _ => None,
                    })
                    .position(|l| l.token("type", |v| v == COMPACT_EDIT).is_some()),
                _ => None,
            };
            written.insert(
                index.unwrap_or(written.len()).min(written.len()),
                Value::Object(edit),
            );
        }
        None => {}
    }
    if !written.is_empty() {
        object.put("context_management", json!({"edits": written}));
    }
}
