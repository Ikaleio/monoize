//! The image endpoints. The codec reads and writes the bodies, and an image goes the same way as
//! any other answer. Here is what only an endpoint knows: its limits, and how a form arrives.

use super::typed_http::forward;
use super::*;
use crate::auth::InternalRequestSource;
use crate::request_capture::{CaptureDownstreamProtocol, multipart_capture_object};
use crate::urp::codec::images::{FormField, FormValue, Operation, openai};
use axum::http::header::CONTENT_TYPE;

mod form;
mod limits;

pub async fn create_image_generation(
    State(state): State<AppState>,
    request: Request,
) -> AppResult<Response> {
    let source = InternalRequestSource::ImageGeneration;
    let mut caller = enter(state, request.uri(), request.headers(), source).await?;
    let crate::payload::JsonBody(body) =
        crate::payload::JsonBody::from_request(request, &caller.state).await?;
    let incoming = draw_json(&mut caller, body, Operation::Generation).await?;
    Ok(forward(caller, incoming).await)
}

pub async fn create_image_edit(
    State(state): State<AppState>,
    request: Request,
) -> AppResult<Response> {
    let source = InternalRequestSource::ImageEdit;
    let mut caller = enter(state, request.uri(), request.headers(), source).await?;
    let content_type = request.headers().get(CONTENT_TYPE);
    let content_type = content_type
        .and_then(|value| value.to_str().ok()?.parse::<mime::Mime>().ok())
        .map(|mime| (mime.type_().to_string(), mime.subtype().to_string(), mime));
    let incoming = match &content_type {
        Some((_, _, mime)) if mime.essence_str() == "multipart/form-data" => {
            let fields = form::read(request, &caller.state).await?;
            draw_form(&mut caller, fields).await?
        }
        Some((kind, subtype, mime))
            if kind == "application"
                && (subtype == "json" || mime.suffix() == Some(mime::JSON)) =>
        {
            let crate::payload::JsonBody(body) =
                crate::payload::JsonBody::from_request(request, &caller.state).await?;
            draw_json(&mut caller, body, Operation::Edit).await?
        }
        _ => {
            return Err(AppError::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "invalid_request",
                "image edits require application/json or multipart/form-data",
            ));
        }
    };
    Ok(forward(caller, incoming).await)
}

async fn enter(
    state: AppState,
    uri: &axum::http::Uri,
    headers: &HeaderMap,
    source: InternalRequestSource,
) -> AppResult<Caller> {
    let state = state
        .with_client_wire(ProviderType::OpenaiImage, uri, headers)
        .for_request()
        .await;
    let mut auth = auth_tenant(headers, &state).await?;
    auth.internal_source.get_or_insert(source);
    let request_id = extract_request_id(headers);
    let client = DownstreamProtocol::Images;
    Ok(Caller::new(
        state,
        auth,
        client,
        headers.clone(),
        request_id,
    ))
}

async fn draw_json(caller: &mut Caller, body: Value, operation: Operation) -> AppResult<Incoming> {
    caller.identify(body.as_object());
    let is_stream = body["stream"] == true;
    caller
        .start_capture(captured_as(operation), is_stream, || body.clone())
        .await;
    let request = openai::decode_request(body, operation)?;
    accept(caller, request, operation).await
}

async fn draw_form(caller: &mut Caller, fields: Vec<FormField>) -> AppResult<Incoming> {
    let texts = || {
        fields.iter().filter_map(|field| match &field.value {
            FormValue::Text(text) => Some((field.name.as_str(), text.as_str())),
            FormValue::File { .. } => None,
        })
    };
    let members = texts()
        .map(|(name, text)| (name.to_owned(), text.into()))
        .collect();
    caller.identify(Some(&members));
    let is_stream = texts().any(|part| part == ("stream", "true"));
    let operation = Operation::Edit;
    caller
        .start_capture(captured_as(operation), is_stream, || {
            multipart_capture_object(&fields)
        })
        .await;
    let request = openai::decode_form(fields)?;
    accept(caller, request, operation).await
}

fn captured_as(operation: Operation) -> CaptureDownstreamProtocol {
    match operation {
        Operation::Generation => CaptureDownstreamProtocol::ImageGenerations,
        Operation::Edit => CaptureDownstreamProtocol::ImageEdits,
    }
}

async fn accept(
    caller: &Caller,
    request: crate::urp::Request,
    operation: Operation,
) -> AppResult<Incoming> {
    limits::check(&request, operation)?;
    let mut incoming = Incoming::new(request);
    caller.accept(&mut incoming).await?;
    Ok(incoming)
}
