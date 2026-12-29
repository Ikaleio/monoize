//! Ids in the history of a request.
//!
//! The provider refuses an item whose id lacks the prefix of its type or has other characters. A
//! history can hold such ids, because a conversation can move here from another vendor.

use super::type_of;
use crate::urp::codec::value::Object;
use serde_json::Value;
use xxhash_rust::xxh3::{xxh3_64, xxh3_128};

/// The items that can get a new id. The provider looks up what an `item_reference` names.
const PREFIXES: [(&str, &str); 12] = [
    ("message", "msg_"),
    ("function_call", "fc_"),
    ("function_call_output", "fco_"),
    ("custom_tool_call", "ctc_"),
    ("custom_tool_call_output", "ctco_"),
    ("agent_message", "amsg_"),
    ("additional_tools", "at_"),
    ("local_shell_call", "lsh_"),
    ("tool_search_call", "tsc_"),
    ("tool_search_output", "tso_"),
    ("web_search_call", "ws_"),
    ("image_generation_call", "ig_"),
];

/// Replaces an id that the provider would refuse. The new one depends only on the old one, so that
/// a longer history repeats it and the prompt cache still fits.
pub(super) fn settle(item: &mut Object) {
    let Some(id) = item.get("id").and_then(Value::as_str) else {
        return;
    };
    let kind = match type_of(item) {
        "" if item.contains_key("role") => "message",
        kind => kind,
    };
    if kind == "reasoning" {
        // The state of a thought belongs to its id, so another one would not make it valid.
        if !fits(id, "rs_") {
            item.shift_remove("id");
        }
        return;
    }
    let known = PREFIXES.iter().find(|(name, _)| *name == kind);
    let Some((_, prefix)) = known.filter(|_| !item.contains_key("encrypted_content")) else {
        return;
    };
    if !id.is_empty() && !fits(id, prefix) {
        let (long, short) = (xxh3_128(id.as_bytes()), xxh3_64(id.as_bytes()));
        item["id"] = format!("{prefix}mz{long:032x}{short:016x}").into();
    }
}

fn fits(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix).is_some_and(is_identifier)
}

pub(super) fn is_identifier(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}
