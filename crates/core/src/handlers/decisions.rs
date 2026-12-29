//! `POST /v1/systemone`, `POST /v1/decisions` and `POST /v1beta/decisions`
//! (`decision-api.spec.md`).

use super::*;
use crate::decision::{DecisionFormat, DecisionRequest, blocked_prompt};
use crate::payload::{JsonBody, JsonKind};
use std::borrow::Cow;

pub(crate) async fn create_system_one(
    State(state): State<Gateway>,
    request: Request,
) -> AppResult<Response> {
    let headers = request.headers().clone();
    let auth = auth_tenant(&headers, &state).await?;
    let state = state.with_client_wire(ProviderType::SystemOne, request.uri(), &headers);
    let JsonBody(body) = JsonBody::from_request(request, &state).await?;
    create_decision(state, auth, headers, body, DecisionFormat::SystemOne).await
}

/// OpenAI and OpenRouter share the path. Only OpenAI lists the questions.
pub(crate) async fn create_decisions(
    State(state): State<Gateway>,
    request: Request,
) -> AppResult<Response> {
    let headers = request.headers().clone();
    let auth = auth_tenant(&headers, &state).await?;
    let uri = request.uri().clone();
    let JsonBody(body) = JsonBody::from_request(request, &state).await?;
    let (provider_type, format) = match body.get("questions") {
        Some(Value::Object(_)) => (
            ProviderType::OpenrouterDecisions,
            DecisionFormat::OpenrouterDecisions,
        ),
        _ => (
            ProviderType::OpenaiDecisions,
            DecisionFormat::OpenaiDecisions,
        ),
    };
    let state = state.with_client_wire(provider_type, &uri, &headers);
    create_decision(state, auth, headers, body, format).await
}

pub(crate) async fn create_gemini_decisions(
    State(state): State<Gateway>,
    request: Request,
) -> Response {
    let create = async {
        let headers = request.headers().clone();
        let state = state.with_client_wire(ProviderType::Gemini, request.uri(), &headers);
        let auth = gemini::authenticate(&headers, request.extensions(), &state).await?;
        let JsonBody(body) = JsonBody::from_request(request, &state).await?;
        create_decision(state, auth, headers, body, DecisionFormat::Gemini).await
    };
    create.await.unwrap_or_else(gemini_error)
}

/// This API of Gemini names an error by a word in `code`, where the others have the HTTP status.
pub(super) fn gemini_error(error: AppError) -> Response {
    // An error of Gemini itself goes out as it came.
    if error.reported.is_some() {
        return error.into_response();
    }
    let (status, mut body) = error_body(DownstreamProtocol::Gemini, &error, None);
    let name = body["error"]["status"].as_str().unwrap_or("INTERNAL");
    let name = name.to_ascii_lowercase();
    let message = body["error"]["message"].take();
    let body = json!({ "error": { "code": name, "message": message } });
    let mut response = (status, Json(body)).into_response();
    crate::error::append_forwarded_headers(&mut response, error.into_inner().forwarded_headers);
    response
}

fn invalid_request(message: impl Into<String>) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message.into())
}

fn unsupported_input(message: impl Into<String>) -> AppError {
    AppError::new(
        StatusCode::BAD_REQUEST,
        "unsupported_decision_input",
        message.into(),
    )
}

async fn create_decision(
    state: Gateway,
    mut auth: crate::auth::AuthResult,
    headers: HeaderMap,
    body: Value,
    downstream: DecisionFormat,
) -> AppResult<Response> {
    let state = state.for_request().await;
    auth.client_session_ids = crate::client_sessions::collect(&headers, body.as_object()).ids;
    let object = body
        .as_object()
        .ok_or_else(|| invalid_request("body must be object"))?;
    let mut logical_model = object
        .get("model")
        .and_then(Value::as_str)
        .filter(|model| !model.trim().is_empty())
        .ok_or_else(|| invalid_request("missing model"))?
        .to_string();
    apply_configured_model_redirects_to_model(&state, &mut logical_model, &mut auth, None);
    ensure_model_allowed(&auth, &logical_model)?;
    let max_multiplier = resolve_max_multiplier_header(&headers, &auth);
    let started_at = Instant::now();
    let routing_stub =
        build_embeddings_routing_stub(&logical_model, max_multiplier, body.get("service_tier"));
    let mut attempts = build_attempts(&state, &routing_stub, &auth, RouteSurface::Decision).await?;
    attach_client_session_id(&mut attempts, extract_client_session_id(&headers), None);
    let endpoint = DecisionForward::plan(downstream, object, &logical_model, &mut attempts)?;
    forward_json_attempts(
        JsonForward {
            state: &state,
            auth: &auth,
            headers: &headers,
            logical_model: &logical_model,
            started_at,
            protocol: crate::capture::CaptureDownstreamProtocol::Decision(downstream),
            body: &body,
        },
        attempts,
        &endpoint,
    )
    .await
}

struct DecisionForward<'a> {
    downstream: DecisionFormat,
    logical_model: &'a str,
    /// Decoded downstream request. Present when a cross-format attempt exists.
    request: Option<DecisionRequest>,
    /// Borrow the native body intact. Only cross-format routes need conversion.
    bodies: Vec<(DecisionFormat, Cow<'a, Map<String, Value>>)>,
}

impl<'a> DecisionForward<'a> {
    /// DR-V7, DR-R5: computes the upstream body for every routed format and
    /// drops attempts whose format cannot carry the request.
    fn plan(
        downstream: DecisionFormat,
        body: &'a Map<String, Value>,
        logical_model: &'a str,
        attempts: &mut Vec<MonoizeAttempt>,
    ) -> AppResult<Self> {
        let routed = |format: DecisionFormat| {
            attempts
                .iter()
                .any(|attempt| attempt.provider_type.decision_format() == Some(format))
        };
        let mut request = None;
        let mut bodies = Vec::new();
        let mut first_error = None;
        for format in DecisionFormat::ALL
            .into_iter()
            .filter(|format| routed(*format))
        {
            if format == downstream {
                bodies.push((format, Cow::Borrowed(body)));
                continue;
            }
            if request.is_none() {
                match downstream.decode_request(body) {
                    Ok(decoded) => request = Some(decoded),
                    Err(message) => {
                        first_error.get_or_insert_with(|| invalid_request(message));
                        continue;
                    }
                }
            }
            let Some(decoded) = request.as_ref() else {
                continue;
            };
            match format.encode_request(decoded) {
                Ok(encoded) => bodies.push((format, Cow::Owned(encoded))),
                Err(message) => {
                    first_error.get_or_insert_with(|| unsupported_input(message));
                }
            }
        }
        let converted_system_one_images = downstream != DecisionFormat::SystemOne
            && bodies.iter().any(|(format, body)| {
                *format == DecisionFormat::SystemOne && body.contains_key("images")
            });
        attempts.retain(|attempt| {
            let format = attempt.provider_type.decision_format();
            if converted_system_one_images
                && format == Some(DecisionFormat::SystemOne)
                && !Self::supports_ollama_images(attempt)
            {
                first_error.get_or_insert_with(|| {
                    unsupported_input("image conversion requires an Ollama system_one channel")
                });
                return false;
            }
            bodies
                .iter()
                .any(|(candidate, _)| format == Some(*candidate))
        });
        if attempts.is_empty()
            && let Some(message) = first_error
        {
            return Err(message);
        }
        Ok(Self {
            downstream,
            logical_model,
            request,
            bodies,
        })
    }

    fn supports_ollama_images(attempt: &MonoizeAttempt) -> bool {
        reqwest::Url::parse(&attempt.base_url)
            .is_ok_and(|url| url.scheme() == "https" && url.host_str() == Some("ollama.com"))
            || matches!(
                attempt.upstream_model.as_str(),
                "clef:cloud" | "clef:27b-cloud"
            )
    }

    fn upstream_format(attempt: &MonoizeAttempt) -> AppResult<DecisionFormat> {
        attempt.provider_type.decision_format().ok_or_else(|| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "decision attempt routed to a non-decision channel",
            )
        })
    }
}

impl JsonForwardEndpoint for DecisionForward<'_> {
    fn same_family(&self, provider: ProviderType) -> bool {
        provider.decision_format() == Some(self.downstream)
    }

    fn upstream_call(&self, attempt: &MonoizeAttempt) -> AppResult<UpstreamCall> {
        let format = Self::upstream_format(attempt)?;
        let mut body = self
            .bodies
            .iter()
            .find(|(candidate, _)| *candidate == format)
            .map(|(_, body)| body.as_ref().clone())
            .ok_or_else(|| {
                AppError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "missing upstream body for routed decision format",
                )
            })?;
        body.remove("max_multiplier");
        body.insert(
            "model".to_string(),
            Value::String(attempt.upstream_model.clone()),
        );
        Ok(UpstreamCall {
            path: format.upstream_path().into(),
            bodies: vec![Value::Object(body)],
            answer: JsonKind::Response,
        })
    }

    fn downstream_body(&self, attempt: &MonoizeAttempt, mut upstream: Value) -> AppResult<Value> {
        let upstream_format = Self::upstream_format(attempt)?;
        if upstream_format == self.downstream {
            // An answer of Gemini names no model.
            if upstream_format != DecisionFormat::Gemini
                && let Some(object) = upstream.as_object_mut()
            {
                object.insert(
                    "model".to_string(),
                    Value::String(self.logical_model.to_string()),
                );
            }
            return Ok(upstream);
        }
        if let Some((reason, message)) = blocked_prompt(&upstream) {
            return Err(AppError::new(StatusCode::BAD_REQUEST, reason, message));
        }
        // DR-S6: a malformed cross-format answer fails this attempt only.
        let decode_error = |message: String| {
            AppError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_decode_error",
                format!(
                    "cannot convert {} response: {message}",
                    upstream_format.upstream_path()
                ),
            )
        };
        let request = self
            .request
            .as_ref()
            .ok_or_else(|| decode_error("missing decoded request".to_string()))?;
        let answers = upstream_format
            .decode_answers(request, &upstream)
            .map_err(decode_error)?;
        self.downstream
            .encode_response(
                request,
                &answers,
                &read_usage(&upstream).unwrap_or_default().counts,
                self.logical_model,
            )
            .map_err(decode_error)
    }
}
