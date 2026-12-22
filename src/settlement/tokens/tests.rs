use super::TokenRates;
use crate::config::ProviderType;
use crate::urp::decode::{openai_chat, openai_responses};
use crate::urp::stream_decode::{
    StreamDecodeContext, StreamDecodeRequest, stream_upstream_to_urp_events,
};
use crate::urp::stream_metrics::StreamRuntimeMetrics;
use crate::urp::{UrpStreamEvent, Usage};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::{Mutex, mpsc};

fn check_charge(usage: &Usage, visible: u64, reasoning: u64) {
    let rates = TokenRates {
        input: Some("1"),
        output: Some("2"),
        reasoning: Some("3"),
        ..Default::default()
    };
    let (lines, amount) = rates.charge(usage).unwrap();
    let quantity = |class: &str| {
        lines
            .iter()
            .find(|line| line["usage_class"] == class)
            .map_or(0, |line| line["quantity"].as_u64().unwrap())
    };
    assert_eq!(quantity("output"), visible);
    assert_eq!(quantity("reasoning_output"), reasoning);
    assert_eq!(amount, i128::from(32 + 2 * visible + 3 * reasoning) * 1000);
}

fn chat_response(output: u64, reasoning: u64, total: u64) -> Value {
    json!({
        "choices": [{"message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
        "usage": {
            "prompt_tokens": 32, "completion_tokens": output, "total_tokens": total,
            "completion_tokens_details": {"reasoning_tokens": reasoning}
        }
    })
}

fn responses_body() -> Value {
    json!({
        "id": "resp_test", "status": "completed", "output": [],
        "usage": {
            "input_tokens": 32, "output_tokens": 100, "total_tokens": 142,
            "output_tokens_details": {"reasoning_tokens": 10}
        }
    })
}

#[test]
fn chat_separate_reasoning_and_inclusive_reasoning_cost_the_same() {
    for output in [9, 119] {
        let mut body = chat_response(output, 110, 151);
        body["usage"]["completion_tokens_details"]["audio_tokens"] = json!(0);
        body["usage"]["completion_tokens_details"]["text_tokens"] = json!(9);
        let usage = openai_chat::decode_response(&body, None)
            .unwrap()
            .usage
            .unwrap();
        assert_eq!(usage.output_tokens, output);
        let wire = crate::urp::encode::openai_chat::encode_chat_usage(&usage);
        assert_eq!(wire["completion_tokens"], output);
        assert_eq!(wire["total_tokens"], 151);
        check_charge(&usage, 9, 110);
        // Custom response transforms round-trip URP through JSON before settlement.
        let restored = serde_json::from_value(serde_json::to_value(&usage).unwrap()).unwrap();
        check_charge(&restored, 9, 110);
    }
}

#[test]
fn responses_separate_reasoning_can_be_smaller_than_visible_output() {
    let usage = openai_responses::decode_response(&responses_body())
        .unwrap()
        .usage
        .unwrap();
    check_charge(&usage, 100, 10);
}

#[test]
fn ambiguous_totals_keep_the_inclusive_split() {
    let mut body = chat_response(100, 10, 132);
    for total in [
        Some(json!(132)),
        Some(json!(999)),
        Some(json!("invalid")),
        None,
    ] {
        if let Some(total) = total {
            body["usage"]["total_tokens"] = total;
        } else {
            body["usage"]
                .as_object_mut()
                .unwrap()
                .remove("total_tokens");
        }
        let usage = openai_chat::decode_response(&body, None)
            .unwrap()
            .usage
            .unwrap();
        check_charge(&usage, 90, 10);
    }
}

#[test]
fn partial_overflowing_and_mixed_usage_keep_reported_output() {
    let mut partial = chat_response(100, 10, 110);
    partial["usage"]
        .as_object_mut()
        .unwrap()
        .remove("prompt_tokens");
    let mut overflow = chat_response(100, 10, u64::MAX);
    overflow["usage"]["prompt_tokens"] = json!(u64::MAX - 100);
    let mut mixed = chat_response(100, 10, 142);
    mixed["usage"]["completion_tokens_details"]["audio_tokens"] = json!(1);
    for body in [partial, overflow, mixed] {
        let usage = openai_chat::decode_response(&body, None)
            .unwrap()
            .usage
            .unwrap();
        assert_eq!(usage.billable_output_tokens(), 100);
    }
}

async fn stream_usage(provider: ProviderType, body: String) -> Option<Usage> {
    let upstream = reqwest::Response::from(
        axum::http::Response::builder()
            .header("content-type", "text/event-stream")
            .body(body)
            .unwrap(),
    );
    let metrics = Arc::new(Mutex::new(StreamRuntimeMetrics::default()));
    let (tx, mut rx) = mpsc::channel(16);
    stream_upstream_to_urp_events(
        &StreamDecodeRequest::with_model("test"),
        None,
        provider,
        upstream,
        tx,
        StreamDecodeContext {
            started_at: None,
            runtime_metrics: Some(metrics.clone()),
            idle_timeout_ms: 1000,
            chat_wire_paths: None,
        },
    )
    .await
    .unwrap();
    while let Some(event) = rx.recv().await {
        if let UrpStreamEvent::ResponseDone { usage, .. } = event {
            let recorded = metrics.lock().await.usage.clone();
            assert_eq!(
                recorded.as_ref().map(Usage::billable_output_tokens),
                usage.as_ref().map(Usage::billable_output_tokens)
            );
            return recorded;
        }
    }
    panic!("missing terminal usage")
}

#[tokio::test]
async fn chat_stream_charges_separate_reasoning_from_usage_chunk() {
    let chunk =
        json!({"choices": [{"index": 0, "delta": {"content": "ok"}, "finish_reason": "stop"}]});
    let end = json!({"choices": [], "usage": chat_response(9, 110, 151)["usage"]});
    let wire = format!("data: {chunk}\n\ndata: {end}\n\ndata: [DONE]\n\n");
    let usage = stream_usage(ProviderType::ChatCompletion, wire)
        .await
        .unwrap();
    check_charge(&usage, 9, 110);
    let without_usage = format!("data: {chunk}\n\ndata: [DONE]\n\n");
    assert!(
        stream_usage(ProviderType::ChatCompletion, without_usage)
            .await
            .is_none()
    );
}

#[tokio::test]
async fn responses_stream_charges_separate_reasoning_from_completed_event() {
    let end = json!({"type": "response.completed", "response": responses_body()});
    let wire = format!("event: response.completed\ndata: {end}\n\n");
    let usage = stream_usage(ProviderType::Responses, wire).await.unwrap();
    check_charge(&usage, 100, 10);
}
