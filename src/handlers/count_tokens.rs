//! The token counting endpoint of Messages. That of Gemini is one of its model actions.

use super::*;
use crate::urp::codec::messages;

pub async fn count_messages_tokens(State(state): State<AppState>, request: Request) -> Response {
    let state = state
        .with_client_wire(ProviderType::Messages, request.uri(), request.headers())
        .for_request()
        .await;
    let request_id = messages_wire_request_id(&canonical_request_id(request.headers()));
    let mut response = count(state, request).await.unwrap_or_else(|error| {
        let client = DownstreamProtocol::AnthropicMessages;
        error_response(client, error, Some(&request_id))
    });
    insert_messages_request_id_header(&mut response, &request_id);
    response
}

async fn count(state: AppState, request: Request) -> AppResult<Response> {
    let headers = request.headers().clone();
    let auth = auth_tenant(&headers, &state).await?;
    let crate::payload::JsonBody(body) =
        crate::payload::JsonBody::from_request(request, &state).await?;
    let client = DownstreamProtocol::AnthropicMessages;
    let mut caller = Caller::new(state, auth, client, headers, None);
    caller.identify(body.as_object());
    let mut incoming = Incoming::new(messages::decode_request(body)?);
    incoming.anthropic = anthropic_client_headers(&caller.headers);
    incoming.request.stream = Some(false);
    caller.accept(&mut incoming).await?;
    let (body, headers) = exchange::count_tokens(caller, incoming).await?;
    Ok(json_with_headers(body, headers))
}
