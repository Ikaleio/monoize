//! Picks the codec of a protocol. Another Monoize speaks URP itself.

use super::*;
use crate::urp::{
    ApiError, Losses, Protocol, Service, StreamEvent, Tier, Unsupported,
    codec::chat::NamedPaths,
    codec::images::{self, Body, Operation},
    codec::{
        Client, DecodeStream, EncodeStream, Malformed, Upstream, chat, gemini, messages, responses,
    },
    remote,
};

pub(in crate::handlers) fn encode_request(
    protocol: Protocol,
    request: Request,
    upstream: &Upstream<'_>,
    losses: &mut Losses,
) -> Result<Body, Unsupported> {
    let json = |value| Body::Json {
        operation: Operation::Generation,
        value,
    };
    match protocol {
        Protocol::Responses => responses::encode_request(request, upstream, losses).map(json),
        Protocol::ChatCompletion => chat::encode_request(request, upstream, losses).map(json),
        Protocol::Messages => messages::encode_request(request, upstream, losses).map(json),
        Protocol::Gemini => gemini::encode_request(request, upstream, losses).map(json),
        Protocol::OpenaiImage => images::openai::encode_request(request, upstream, losses),
        Protocol::OpenrouterImage => images::openrouter::encode_request(request, upstream, losses),
        Protocol::Replicate => images::replicate::encode_request(request, upstream, losses),
    }
}

/// Meter what this channel actually requested, including operator overrides. A tier that the
/// encoder left out must not be billed just because a different protocol accepted it.
pub(super) fn sent_service(protocol: Protocol, body: &Body) -> Service {
    let Body::Json { value, .. } = body else {
        return Service::default();
    };
    let field = |key: &str| value.get(key).and_then(Value::as_str);
    let tier = match protocol {
        Protocol::Gemini => field("serviceTier").or_else(|| field("service_tier")),
        Protocol::Messages | Protocol::Responses | Protocol::ChatCompletion => {
            field("service_tier")
        }
        _ => return Service::default(),
    };
    let mut service = Service {
        tier: tier.map(|name| Tier::read(protocol, name)),
        ..Service::default()
    };
    if protocol == Protocol::Messages {
        service.speed = field("speed").map(str::to_owned);
        service.region = field("inference_geo").map(str::to_owned);
    }
    service
}

/// The members of a Chat reply that the operator named for the model of this attempt.
pub(super) fn named_paths(attempt: &MonoizeAttempt) -> Option<NamedPaths> {
    let is_chat = attempt.provider_type == ProviderType::ChatCompletion;
    NamedPaths::of(attempt.resolved_capabilities().filter(|_| is_chat)?)
}

/// Moves what stands at the named paths to where the decoder looks for it.
pub(super) struct NamedDecoder {
    pub(super) paths: NamedPaths,
    pub(super) decoder: Box<dyn DecodeStream + Send>,
}

impl DecodeStream for NamedDecoder {
    fn push(&mut self, name: Option<&str>, mut data: Value) -> Vec<StreamEvent> {
        self.paths.apply(&mut data);
        self.decoder.push(name, data)
    }

    fn finish(&mut self) -> Vec<StreamEvent> {
        self.decoder.finish()
    }
}

pub fn decode_response(upstream: Option<Protocol>, body: Value) -> Result<Response, Malformed> {
    match upstream {
        None => remote::decode_response(body),
        Some(Protocol::Responses) => responses::decode_response(body),
        Some(Protocol::ChatCompletion) => chat::decode_response(body),
        Some(Protocol::Messages) => messages::decode_response(body),
        Some(Protocol::Gemini) => gemini::decode_response(body),
        Some(Protocol::OpenaiImage) => images::openai::decode_response(body),
        Some(Protocol::OpenrouterImage) => images::openrouter::decode_response(body),
        Some(Protocol::Replicate) => images::replicate::decode_response(body),
    }
}

pub(in crate::handlers) fn decode_error(upstream: Option<Protocol>, body: Value) -> ApiError {
    match upstream {
        None => remote::decode_error(body),
        Some(Protocol::Responses) => responses::decode_error(body),
        Some(Protocol::ChatCompletion) => chat::decode_error(body),
        Some(Protocol::Messages) => messages::decode_error(body),
        Some(Protocol::Gemini) => gemini::decode_error(body),
        Some(Protocol::OpenaiImage) => images::openai::decode_error(body),
        Some(Protocol::OpenrouterImage) => images::openrouter::decode_error(body),
        Some(Protocol::Replicate) => images::replicate::decode_error(body),
    }
}

/// The body of a failed request, and its HTTP status.
pub(in crate::handlers) fn encode_error(
    protocol: DownstreamProtocol,
    error: ApiError,
    request_id: Option<&str>,
) -> (u16, Value) {
    match protocol {
        DownstreamProtocol::Urp => {
            let status = error.status.unwrap_or(StatusCode::BAD_GATEWAY.as_u16());
            (status, remote::encode_error(&error))
        }
        DownstreamProtocol::Responses => responses::encode_error(error),
        DownstreamProtocol::ChatCompletions => chat::encode_error(error),
        DownstreamProtocol::AnthropicMessages => messages::encode_error(error, request_id),
        DownstreamProtocol::Gemini => gemini::encode_error(error),
        DownstreamProtocol::Images => images::openai::encode_error(error),
    }
}

pub fn stream_decoder(upstream: Option<Protocol>) -> Box<dyn DecodeStream + Send> {
    match upstream {
        None => Box::new(remote::StreamDecoder::new()),
        Some(Protocol::Responses) => Box::new(responses::StreamDecoder::new()),
        Some(Protocol::ChatCompletion) => Box::new(chat::StreamDecoder::new()),
        Some(Protocol::Messages) => Box::new(messages::StreamDecoder::new()),
        Some(Protocol::Gemini) => Box::new(gemini::StreamDecoder::new()),
        Some(Protocol::OpenaiImage) => Box::new(images::openai::StreamDecoder::new()),
        Some(Protocol::OpenrouterImage) => Box::new(images::openrouter::StreamDecoder::new()),
        Some(Protocol::Replicate) => Box::new(images::replicate::StreamDecoder::new()),
    }
}

pub(in crate::handlers) fn encode_response(
    protocol: DownstreamProtocol,
    response: Response,
    client: &Client<'_>,
    losses: &mut Losses,
) -> Result<Value, Unsupported> {
    match protocol {
        DownstreamProtocol::Urp => Ok(remote::encode_response(&response)),
        DownstreamProtocol::Responses => responses::encode_response(response, client, losses),
        DownstreamProtocol::ChatCompletions => chat::encode_response(response, client, losses),
        DownstreamProtocol::AnthropicMessages => {
            messages::encode_response(response, client, losses)
        }
        DownstreamProtocol::Gemini => gemini::encode_response(response, client, losses),
        DownstreamProtocol::Images => images::openai::encode_response(response, client, losses),
    }
}

pub(in crate::handlers) fn stream_encoder(
    protocol: DownstreamProtocol,
    client: &Client<'_>,
) -> Box<dyn EncodeStream + Send> {
    match protocol {
        DownstreamProtocol::Urp => Box::new(remote::StreamEncoder::new()),
        DownstreamProtocol::Responses => Box::new(responses::StreamEncoder::new(client)),
        DownstreamProtocol::ChatCompletions => Box::new(chat::StreamEncoder::new(client)),
        DownstreamProtocol::AnthropicMessages => Box::new(messages::StreamEncoder::new(client)),
        DownstreamProtocol::Gemini => Box::new(gemini::StreamEncoder::new(client)),
        DownstreamProtocol::Images => Box::new(images::openai::StreamEncoder::new(client)),
    }
}
