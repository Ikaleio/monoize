//! Counts the tokens of a request without running it.

use super::errors::{Failure, call_failure};
use super::*;
use crate::error::ForwardedHeaders;
use crate::payload::JsonKind;
use crate::urp::codec::images::Body;

/// What the endpoint of Messages takes. It refuses any other member.
const MESSAGES: [&str; 11] = [
    "model",
    "messages",
    "system",
    "tools",
    "tool_choice",
    "thinking",
    "output_config",
    "cache_control",
    "speed",
    "context_management",
    "mcp_servers",
];

const RESPONSES: [&str; 13] = [
    "access_programs",
    "conversation",
    "input",
    "instructions",
    "model",
    "parallel_tool_calls",
    "personality",
    "previous_response_id",
    "reasoning",
    "text",
    "tool_choice",
    "tools",
    "truncation",
];

const GEMINI: [&str; 11] = [
    "contents",
    "tools",
    "toolConfig",
    "safetySettings",
    "systemInstruction",
    "generationConfig",
    "cachedContent",
    "serviceTier",
    "continuationToken",
    "labels",
    "store",
];

/// Details that only Gemini reports.
const GEMINI_DETAILS: [&str; 3] = [
    "cachedContentTokenCount",
    "promptTokensDetails",
    "cacheTokensDetails",
];

/// Asks the first channel that can count, and that a failure of another request does not rule out.
pub(in crate::handlers) async fn count_tokens(
    caller: Caller,
    mut incoming: Incoming,
) -> AppResult<(Value, ForwardedHeaders)> {
    let session = extract_client_session_id(&caller.headers);
    let routing = build_routing_stub(&incoming.request, session.as_deref(), caller.max_multiplier);
    let mut attempts = build_attempts(
        &caller.state,
        &routing,
        &caller.auth,
        RouteSurface::CountTokens,
    )
    .await?;
    attach_client_session_id(&mut attempts, session, Some(&incoming));
    bind_media_request_routes(&mut incoming.request, &mut attempts, caller.client)?;
    admit_search(
        &mut incoming.request,
        &mut attempts,
        RouteSurface::CountTokens,
    )?;
    let call = Call::new(caller, &mut incoming, SocketIdentity::default(), None).await;
    let mut request = Some(incoming.request);
    let mut attempts = AttemptDriver::ignoring_channel_health(attempts);
    while let Some(mut slot) = attempts.next(&call.state).await {
        let request = match slot.position.final_slot {
            true => request.take(),
            false => request.clone(),
        };
        let request = request.expect("only the last attempt takes the request");
        match Box::pin(call.count(&mut slot, request)).await {
            Ok(answer) => return Ok(answer),
            Err(failure) => {
                attempts
                    .count_failure(&call.state, slot, &failure.error, failure.class)
                    .await;
            }
        }
    }
    // Some Responses-compatible channels implement generation but not input_tokens. Give the
    // client the same signal as a channel without a counter, not the vendor's endpoint error.
    let unavailable = attempts.last_failed_attempt.as_ref().is_none_or(|attempt| {
        attempt.provider_type == ProviderType::Responses
            && matches!(
                attempts
                    .tried_providers
                    .last()
                    .and_then(|last| last.upstream_status),
                Some(404 | 405 | 501)
            )
    });
    if unavailable {
        return Err(AppError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            format!(
                "token counting is not available for model {}",
                call.logical_model
            ),
        ));
    }
    Err(attempts.exhausted_error(&call.logical_model, call.client))
}

impl Call {
    async fn count(
        &self,
        slot: &mut AttemptSlot,
        request: Request,
    ) -> Result<(Value, ForwardedHeaders), Failure> {
        let attempt = &mut slot.attempt;
        let prepared = self.prepare(attempt, request, None).await?;
        let Body::Json { value: body, .. } = prepared.body else {
            unreachable!("only an image edit is a form");
        };
        let is_gemini = attempt.provider_type == ProviderType::Gemini;
        let (path, mut body) = match attempt.provider_type {
            ProviderType::Gemini => {
                let model = gemini_upstream_model(&prepared.model);
                let mut body = only(body, &GEMINI);
                body["model"] = format!("models/{model}").into();
                let body = json!({"generateContentRequest": body});
                (gemini_model_path(model, "countTokens"), body)
            }
            ProviderType::Messages => {
                let path = "/v1/messages/count_tokens".to_owned();
                (path, only(body, &MESSAGES))
            }
            ProviderType::Responses => {
                let path = "/v1/responses/input_tokens".to_owned();
                (path, only(body, &RESPONSES))
            }
            _ => unreachable!("only channels with a token counter are admitted"),
        };
        let sent = call_json_attempt(
            &self.state,
            attempt,
            &path,
            &mut body,
            false,
            JsonKind::Response,
        )
        .await;
        let (mut answer, headers, _) = sent.map_err(|error| match error {
            JsonCallError::Local(error) => Failure::skip(error),
            JsonCallError::Upstream(error) => call_failure(error, attempt.provider_type, self.mask),
        })?;
        let same = self.client.is_same_family(attempt.provider_type);
        let headers = if same { headers } else { Vec::new() };
        let field = if is_gemini {
            "totalTokens"
        } else {
            "input_tokens"
        };
        let Some(count) = answer[field].as_u64() else {
            let mut error = AppError::new(
                StatusCode::BAD_GATEWAY,
                "invalid_upstream_response",
                "upstream response has no valid token count",
            );
            error.forwarded_headers = headers;
            return Err(Failure::skip(error));
        };
        if self.client != DownstreamProtocol::Gemini {
            return Ok((json!({"input_tokens": count}), headers));
        }
        let mut body = json!({"totalTokens": count});
        for name in GEMINI_DETAILS {
            if let Some(value) = answer.get_mut(name).filter(|_| is_gemini) {
                body[name] = value.take();
            }
        }
        Ok((body, headers))
    }
}

fn only(mut body: Value, accepted: &[&str]) -> Value {
    if let Some(members) = body.as_object_mut() {
        members.retain(|name, _| accepted.contains(&name.as_str()));
    }
    body
}
