use crate::urp::encode::{usage_input_details, usage_output_details};
use crate::urp::{CHAT_CACHE_COUNTER_SHAPE_EXTRA_KEY, Usage, is_internal_key};
use serde_json::{Map, Value, json};

/// DC7a: the Chat `usage` object for non-stream responses and the stream usage chunk.
pub(crate) fn encode_chat_usage(usage: &Usage) -> Value {
    let aggregate = usage.accounting();
    let usage = aggregate.as_ref();
    let input_details = usage_input_details(usage);
    let output_details = usage_output_details(usage);
    let shape = usage.extra_body.get(CHAT_CACHE_COUNTER_SHAPE_EXTRA_KEY);
    let mut prompt_details = Map::new();
    if input_details.cache_read_tokens > 0 || shape.is_none_or(|s| s.get("cached_tokens").is_some())
    {
        prompt_details.insert(
            "cached_tokens".into(),
            json!(input_details.cache_read_tokens),
        );
    }
    let creation = shape.is_some_and(|s| s.get("cache_creation_tokens").is_some());
    let write = shape.is_some_and(|s| s.get("cache_write_tokens").is_some());
    if write || (!creation && input_details.cache_creation_tokens > 0) {
        prompt_details.insert(
            "cache_write_tokens".into(),
            json!(input_details.cache_creation_tokens),
        );
    }
    if creation {
        prompt_details.insert(
            "cache_creation_tokens".into(),
            json!(input_details.cache_creation_tokens),
        );
    }
    if input_details.tool_prompt_tokens > 0 {
        prompt_details.insert(
            "tool_prompt_tokens".into(),
            json!(input_details.tool_prompt_tokens),
        );
    }
    // Some Chat providers count reasoning separately from visible completion tokens.
    // Never add it unconditionally: other providers already include it in completion_tokens.
    let total = usage
        .extra_body
        .get("total_tokens")
        .and_then(crate::urp::decode::value_to_u64)
        .unwrap_or_default()
        .max(usage.total_tokens());
    let mut usage_value = json!({
        "prompt_tokens": usage.input_tokens,
        "completion_tokens": usage.output_tokens,
        "total_tokens": total,
        "completion_tokens_details": {
            "reasoning_tokens": output_details.reasoning_tokens,
            "accepted_prediction_tokens": output_details.accepted_prediction_tokens,
            "rejected_prediction_tokens": output_details.rejected_prediction_tokens
        },
        "prompt_tokens_details": prompt_details,
    });
    let usage_obj = usage_value.as_object_mut().expect("chat usage object");
    for detail_key in ["prompt_tokens_details", "completion_tokens_details"] {
        let Some(extra_detail) = usage.extra_body.get(detail_key).and_then(Value::as_object) else {
            continue;
        };
        let Some(generated_detail) = usage_obj.get_mut(detail_key).and_then(Value::as_object_mut)
        else {
            continue;
        };
        for (key, value) in extra_detail {
            if !is_internal_key(key) {
                generated_detail
                    .entry(key.clone())
                    .or_insert_with(|| value.clone());
            }
        }
    }
    for (key, value) in &usage.extra_body {
        if !is_internal_key(key)
            && !matches!(
                key.as_str(),
                "prompt_tokens_details"
                    | "completion_tokens_details"
                    | "input_tokens_details"
                    | "output_tokens_details"
                    | "cost"
                    | "cost_details"
                    | "is_byok"
            )
        {
            usage_obj
                .entry(key.clone())
                .or_insert_with(|| value.clone());
        }
    }
    crate::urp::usage::write_modality(
        &mut usage_value["prompt_tokens_details"],
        &input_details.modality_breakdown,
    );
    crate::urp::usage::write_modality(
        &mut usage_value["completion_tokens_details"],
        &output_details.modality_breakdown,
    );
    if let Some(split) = &input_details.cache_write_tokens_details {
        usage_value["prompt_tokens_details"]["cache_write_tokens_details"] = json!(split);
    } else if let Some(detail) = usage_value["prompt_tokens_details"].as_object_mut() {
        detail.remove("cache_write_tokens_details");
    }
    usage_value
}
