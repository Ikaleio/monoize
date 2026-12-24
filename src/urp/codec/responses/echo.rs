//! The controls of the request, which a response object repeats.

use super::encode;
use crate::urp::{Losses, Place, Request, Transcript, codec::value::Object};
use serde_json::{Value, json};

/// Every other member of a request stays off the response object.
const REPEATED: [&str; 16] = [
    "instructions",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "temperature",
    "top_p",
    "top_logprobs",
    "reasoning",
    "max_output_tokens",
    "max_tool_calls",
    "metadata",
    "truncation",
    "service_tier",
    "prompt_cache_key",
    "user",
    "background",
];

/// The controls for the answer of a provider that repeats none, with the defaults of the protocol
/// for those that the client left out.
pub(super) fn controls(request: &Request) -> Object {
    let mut controls = defaults();
    // Any conflict was reported when the request was sent.
    let written = encode::write(repeated(request), true, &mut Losses::default());
    if let Ok(Value::Object(mut written)) = written {
        for key in REPEATED {
            if let Some(value) = written.shift_remove(key) {
                controls.insert(key.to_owned(), value);
            }
        }
    }
    controls
}

fn defaults() -> Object {
    let defaults = json!({
        "previous_response_id": null,
        "instructions": null,
        "tools": [],
        "tool_choice": "auto",
        "truncation": "disabled",
        "parallel_tool_calls": true,
        "top_p": 1.0,
        "presence_penalty": 0,
        "frequency_penalty": 0,
        "top_logprobs": 0,
        "temperature": 1.0,
        "reasoning": null,
        "max_output_tokens": null,
        "max_tool_calls": null,
        "store": false,
        "background": false,
        "metadata": {},
        "prompt_cache_key": null,
        "user": null,
    });
    match defaults {
        Value::Object(defaults) => defaults,
        _ => Object::new(),
    }
}

/// The request without its conversation, which can be large.
fn repeated(request: &Request) -> Request {
    let input = &request.input;
    let instructions = input.nodes.iter().take_while(|node| {
        let message = input.message(node);
        message.is_some_and(|message| message.place == Place::Instructions)
    });
    let nodes: Vec<_> = instructions.cloned().collect();
    let used = nodes.last().and_then(|node| node.msg);
    let messages = used.map_or(0, |id| id.0 as usize + 1);
    Request {
        input: Transcript {
            messages: input.messages[..messages].to_vec(),
            nodes,
        },
        max_output_tokens: request.max_output_tokens,
        temperature: request.temperature.clone(),
        top_p: request.top_p.clone(),
        logprobs: request.logprobs.clone(),
        reasoning: request.reasoning.clone(),
        tools: request.tools.clone(),
        tool_choice: request.tool_choice.clone(),
        parallel_tool_calls: request.parallel_tool_calls,
        cache: request.cache.clone(),
        service: request.service.clone(),
        background: request.background,
        user: request.user.clone(),
        metadata: request.metadata.clone(),
        native: request.native.clone(),
        ..Request::default()
    }
}
