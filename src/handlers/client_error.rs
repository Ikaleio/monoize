//! The answer to a request that failed, in the protocol of its client.

use super::*;

/// `request_id` is for Messages, whose errors repeat it.
pub(crate) fn error_response(
    client: DownstreamProtocol,
    error: AppError,
    request_id: Option<&str>,
) -> Response {
    let headers = &error.forwarded_headers;
    // Only an upstream of the same protocol hands its own id on.
    let relayed = headers.iter().find(|(name, _)| name == "request-id");
    let request_id = relayed
        .and_then(|(_, value)| value.to_str().ok())
        .or(request_id)
        .map(str::to_owned);
    let (status, body) = error_body(client, &error, request_id.as_deref());
    let mut response = (status, Json(body)).into_response();
    crate::error::append_forwarded_headers(&mut response, error.into_inner().forwarded_headers);
    if let Some(id) = request_id.filter(|_| client == DownstreamProtocol::AnthropicMessages) {
        insert_messages_request_id_header(&mut response, &id);
    }
    response
}

pub(super) fn error_body(
    client: DownstreamProtocol,
    error: &AppError,
    request_id: Option<&str>,
) -> (StatusCode, Value) {
    let (status, mut body) =
        exchange::encode_error(client, exchange::client_error(error), request_id);
    if let Some(failure) = &error.credential_failure {
        failure.insert_into(&mut body["error"]);
    }
    (StatusCode::from_u16(status).unwrap_or(error.status), body)
}
