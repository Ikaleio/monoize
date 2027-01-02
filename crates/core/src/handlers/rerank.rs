//! `POST /v1/rerank` (Cohere / Jina / vLLM / SiliconFlow compatible).

use super::*;
use crate::payload::{JsonBody, JsonKind};
use crate::urp::Protocol;

pub(crate) async fn create_rerank(
    State(state): State<Gateway>,
    request: Request,
) -> AppResult<Response> {
    let headers = request.headers().clone();
    let state = state
        .with_client_wire(ProviderType::ChatCompletion, request.uri(), &headers)
        .for_request()
        .await;
    let auth = auth_tenant(&headers, &state).await?;
    let JsonBody(body) = JsonBody::from_request(request, &state).await?;
    rerank(&state, auth, &headers, &body).await
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
}

async fn rerank(
    state: &Gateway,
    mut auth: crate::auth::AuthResult,
    headers: &HeaderMap,
    body: &Value,
) -> AppResult<Response> {
    let started_at = Instant::now();
    let object = body
        .as_object()
        .ok_or_else(|| invalid("body must be object"))?;
    let mut logical_model = object
        .get("model")
        .and_then(Value::as_str)
        .filter(|model| !model.trim().is_empty())
        .ok_or_else(|| invalid("missing model"))?
        .to_owned();
    if object.get("query").is_none_or(Value::is_null) {
        return Err(invalid("missing query"));
    }
    if !object
        .get("documents")
        .and_then(Value::as_array)
        .is_some_and(|docs| !docs.is_empty())
    {
        return Err(invalid("documents must be a non-empty array"));
    }
    auth.client_session_ids = crate::client_sessions::collect(headers, Some(object)).ids;
    apply_configured_model_redirects_to_model(state, &mut logical_model, &mut auth, None);
    ensure_model_allowed(&auth, &logical_model)?;
    let max_multiplier = resolve_max_multiplier_header(headers, &auth);
    let routing =
        build_embeddings_routing_stub(&logical_model, max_multiplier, object.get("service_tier"));
    let mut attempts = build_attempts(state, &routing, &auth, RouteSurface::Rerank).await?;
    attach_client_session_id(&mut attempts, extract_client_session_id(headers), None);
    let endpoint = RerankForward {
        body: object,
        logical_model: &logical_model,
    };
    forward_json_attempts(
        JsonForward {
            state,
            auth: &auth,
            headers,
            logical_model: &logical_model,
            started_at,
            protocol: crate::capture::CaptureDownstreamProtocol::Rerank,
            body,
        },
        attempts,
        &endpoint,
    )
    .await
}

struct RerankForward<'a> {
    body: &'a Map<String, Value>,
    logical_model: &'a str,
}

impl JsonForwardEndpoint for RerankForward<'_> {
    fn same_family(&self, provider: ProviderType) -> bool {
        matches!(
            provider,
            ProviderType::ChatCompletion | ProviderType::Responses | ProviderType::Urp
        )
    }

    fn error_protocol(&self, _provider: ProviderType) -> Option<Protocol> {
        Some(Protocol::ChatCompletion)
    }

    fn upstream_call(&self, attempt: &MonoizeAttempt) -> AppResult<UpstreamCall> {
        let mut body = self.body.clone();
        body.remove("max_multiplier");
        body.insert(
            "model".to_owned(),
            Value::String(attempt.upstream_model.clone()),
        );
        Ok(UpstreamCall {
            path: "/v1/rerank".into(),
            bodies: vec![Value::Object(body)],
            answer: JsonKind::Response,
        })
    }

    fn downstream_body(&self, _attempt: &MonoizeAttempt, mut upstream: Value) -> AppResult<Value> {
        if let Some(object) = upstream.as_object_mut()
            && object.contains_key("model")
        {
            object.insert(
                "model".to_owned(),
                Value::String(self.logical_model.to_owned()),
            );
        }
        Ok(upstream)
    }
}
