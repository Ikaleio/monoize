//! The endpoints for Responses, Chat Completions and Messages.

use super::exchange::{Framing, stream_response, whole_response};
use super::*;
use crate::urp::codec::{chat, messages, responses};

#[path = "wire_bookmark.rs"]
mod wire_bookmark;

/// The input that an earlier turn already decoded. The body only holds what is new.
enum KnownInput {
    Http(wire_bookmark::Prefix),
    Ws(responses_websocket::WsUrpPrefix),
}

pub(crate) async fn create_response(
    State(state): State<Gateway>,
    request: Request,
) -> AppResult<Response> {
    let window = request.uri().path().ends_with("/compact");
    let state = state
        .with_client_wire(ProviderType::Responses, request.uri(), request.headers())
        .for_request()
        .await;
    let headers = request.headers().clone();
    let auth = auth_tenant(&headers, &state).await?;
    let (body, known) = wire_bookmark::read(request, &state, &auth).await?;
    let caller = responses_caller(state, auth, headers);
    respond(caller, body, known.map(KnownInput::Http), window).await
}

pub(crate) async fn create_response_prefer_websocket(
    state: Gateway,
    headers: HeaderMap,
    body: Value,
    turn: crate::upstream_websocket::ResponsesWsTurn,
    known: Option<responses_websocket::WsUrpPrefix>,
) -> AppResult<Response> {
    let state = state.for_request().await;
    let auth = auth_tenant(&headers, &state).await?;
    let caller = Caller {
        turn: Some(turn),
        ..responses_caller(state, auth, headers)
    };
    respond(caller, body, known.map(KnownInput::Ws), false).await
}

fn responses_caller(state: Gateway, auth: crate::auth::AuthResult, headers: HeaderMap) -> Caller {
    let request_id = extract_request_id(&headers);
    Caller::new(
        state,
        auth,
        DownstreamProtocol::Responses,
        headers,
        request_id,
    )
}

async fn respond(
    mut caller: Caller,
    body: Value,
    known: Option<KnownInput>,
    window: bool,
) -> AppResult<Response> {
    caller.identify(body.as_object());
    caller
        .open_capture(caller.client.into(), body["stream"] == true)
        .await;
    if let Some(capture) = &caller.capture {
        let whole = match &known {
            Some(KnownInput::Http(prefix)) => prefix.full_input(),
            Some(KnownInput::Ws(prefix)) => Some(prefix.full_input(&body).await?),
            None => None,
        };
        let whole = whole.unwrap_or_else(|| body.clone());
        capture.client_request(&caller.headers, whole);
    }
    let request = match known {
        Some(KnownInput::Http(prefix)) => prefix.decode(body)?,
        Some(KnownInput::Ws(prefix)) => prefix.decode(body).await?,
        None => responses::decode_request(body)?,
    };
    let mut incoming = Incoming::new(request);
    if window {
        if incoming.request.stream == Some(true) || incoming.request.compaction.is_some() {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "The compact endpoint returns a complete window. Omit stream and compaction controls.",
            ));
        }
        incoming.request.compaction = Some(urp::Compact::Window);
    }
    caller.accept(&mut incoming).await?;
    if incoming.request.background == Some(true) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "background_not_supported",
            "background not supported",
        ));
    }
    let turn = caller.turn.as_ref();
    responses_history::prepare(
        &caller.state,
        &caller.auth,
        &mut incoming,
        turn,
        &caller.headers,
    )?;
    if window {
        // A previous response can supply the input, but the replacement window is stateless.
        incoming.history = None;
    }
    Ok(forward(caller, incoming).await)
}

pub(crate) async fn create_chat_completions(
    State(state): State<Gateway>,
    request: Request,
) -> AppResult<Response> {
    let state = state
        .with_client_wire(
            ProviderType::ChatCompletion,
            request.uri(),
            request.headers(),
        )
        .for_request()
        .await;
    let headers = request.headers().clone();
    let auth = auth_tenant(&headers, &state).await?;
    let crate::payload::JsonBody(body) =
        crate::payload::JsonBody::from_request(request, &state).await?;
    let request_id = extract_request_id(&headers);
    let client = DownstreamProtocol::ChatCompletions;
    let mut caller = Caller::new(state, auth, client, headers, request_id);
    caller.receive(&body, body["stream"] == true).await;
    let mut incoming = Incoming::new(chat::decode_request(body)?);
    caller.accept(&mut incoming).await?;
    Ok(forward(caller, incoming).await)
}

pub(crate) async fn create_messages(State(state): State<Gateway>, request: Request) -> Response {
    let state = state
        .with_client_wire(ProviderType::Messages, request.uri(), request.headers())
        .for_request()
        .await;
    let request_id = canonical_request_id(request.headers());
    let wire_request_id = messages_wire_request_id(&request_id);
    let mut response = send_message(state, request, request_id)
        .await
        .unwrap_or_else(|error| {
            let client = DownstreamProtocol::AnthropicMessages;
            error_response(client, error, Some(&wire_request_id))
        });
    insert_messages_request_id_header(&mut response, &wire_request_id);
    response
}

async fn send_message(state: Gateway, request: Request, request_id: String) -> AppResult<Response> {
    let headers = request.headers().clone();
    let auth = auth_tenant(&headers, &state).await?;
    let crate::payload::JsonBody(body) =
        crate::payload::JsonBody::from_request(request, &state).await?;
    let client = DownstreamProtocol::AnthropicMessages;
    let mut caller = Caller::new(state, auth, client, headers, Some(request_id));
    caller.receive(&body, body["stream"] == true).await;
    let mut incoming = Incoming::new(messages::decode_request(body)?);
    incoming.anthropic = anthropic_client_headers(&caller.headers);
    caller.accept(&mut incoming).await?;
    Ok(forward(caller, incoming).await)
}

/// Answers as a stream or in one piece, whichever the client asked for.
pub(super) async fn forward(caller: Caller, incoming: Incoming) -> Response {
    let client = caller.client;
    let request_id = caller.request_id.as_deref().map(messages_wire_request_id);
    answer(caller, incoming)
        .await
        .unwrap_or_else(|error| error_response(client, error, request_id.as_deref()))
}

async fn answer(caller: Caller, incoming: Incoming) -> AppResult<Response> {
    if incoming.request.stream == Some(true) {
        let keep_alive = match caller.client {
            DownstreamProtocol::AnthropicMessages => messages_stream_keep_alive(),
            _ => api_stream_keep_alive(),
        };
        return stream_response(caller, incoming, Framing::Sse(keep_alive)).await;
    }
    let (body, headers) = whole_response(caller, incoming).await?;
    Ok(json_with_headers(body, headers))
}
