use crate::urp;
use serde_json::Value;
use std::collections::HashMap;

pub(crate) use crate::urp::stream_metrics::{
    ResponseBillingFields, first_map_string, non_empty_trimmed,
    record_stream_response_billing_fields, response_inference_geo, response_service_tier,
    usage_service_tier,
};
pub(crate) use crate::urp::usage::parse_usage_from_responses_object;

pub(super) fn parse_usage_from_embeddings_object(obj: &Value) -> Option<urp::Usage> {
    let usage = obj.get("usage")?.as_object()?;
    let input_tokens = usage.get("prompt_tokens")?.as_u64()?;
    let total_tokens = usage.get("total_tokens")?.as_u64()?;
    let mut extra_body = HashMap::new();
    extra_body.insert("total_tokens".to_string(), Value::from(total_tokens));
    Some(urp::Usage {
        iterations: None,
        reported_token_counts: false,
        input_tokens,
        output_tokens: 0,
        input_details: None,
        output_details: None,
        extra_body,
    })
}
