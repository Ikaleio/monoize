//! `POST /v1/embeddings`, and the embedding actions of a Gemini model.

use super::*;
use crate::embedding::{EmbeddingFormat, EmbeddingRequest, check_model};
use crate::payload::{JsonBody, JsonKind};
use crate::urp::{ChatDialect, Protocol};
use std::borrow::Cow;

pub(super) const GEMINI_ACTIONS: [&str; 2] = ["embedContent", "batchEmbedContents"];

/// The path of a Gemini request, which its body does not repeat.
pub(super) struct GeminiEmbedding {
    pub(super) model: String,
    /// One of [`GEMINI_ACTIONS`].
    pub(super) action: &'static str,
    pub(super) is_v1: bool,
}

pub(crate) async fn create_embeddings(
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
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .filter(|model| !model.trim().is_empty())
        .ok_or_else(|| invalid("missing model"))?
        .to_owned();
    embed(&state, auth, &headers, &body, model, None).await
}

pub(super) async fn create_gemini_embeddings(
    state: Gateway,
    auth: crate::auth::AuthResult,
    request: Request,
    target: GeminiEmbedding,
) -> AppResult<Response> {
    let headers = request.headers().clone();
    let JsonBody(body) = JsonBody::from_request(request, &state).await?;
    check_model(&body, &target.model).map_err(invalid)?;
    let model = target.model.clone();
    embed(&state, auth, &headers, &body, model, Some(target)).await
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message)
}

async fn embed(
    state: &Gateway,
    mut auth: crate::auth::AuthResult,
    headers: &HeaderMap,
    body: &Value,
    mut logical_model: String,
    gemini: Option<GeminiEmbedding>,
) -> AppResult<Response> {
    let started_at = Instant::now();
    auth.client_session_ids = crate::client_sessions::collect(headers, body.as_object()).ids;
    apply_configured_model_redirects_to_model(state, &mut logical_model, &mut auth, None);
    ensure_model_allowed(&auth, &logical_model)?;
    let max_multiplier = resolve_max_multiplier_header(headers, &auth);
    let routing =
        build_embeddings_routing_stub(&logical_model, max_multiplier, body.get("service_tier"));
    let mut attempts = build_attempts(state, &routing, &auth, RouteSurface::Embeddings).await?;
    attach_client_session_id(&mut attempts, extract_client_session_id(headers), None);
    let endpoint = EmbeddingForward::plan(gemini, body, &logical_model, &mut attempts)?;
    forward_json_attempts(
        JsonForward {
            state,
            auth: &auth,
            headers,
            logical_model: &logical_model,
            started_at,
            protocol: crate::capture::CaptureDownstreamProtocol::Embeddings,
            body,
        },
        attempts,
        &endpoint,
    )
    .await
}

struct EmbeddingForward<'a> {
    gemini: Option<GeminiEmbedding>,
    logical_model: &'a str,
    /// Present when an attempt changes the format.
    request: Option<EmbeddingRequest>,
    bodies: Vec<(EmbeddingFormat, Vec<Cow<'a, Value>>)>,
}

impl<'a> EmbeddingForward<'a> {
    /// Computes the upstream bodies for every routed format, and drops the attempts whose format
    /// cannot carry the request.
    fn plan(
        gemini: Option<GeminiEmbedding>,
        body: &'a Value,
        logical_model: &'a str,
        attempts: &mut Vec<MonoizeAttempt>,
    ) -> AppResult<Self> {
        let mut plan = Self {
            gemini,
            logical_model,
            request: None,
            bodies: Vec::new(),
        };
        let mut refusal = None;
        let mut refused = Vec::new();
        attempts.retain(|attempt| {
            let format = upstream_format(attempt);
            if refused.contains(&format) {
                return false;
            }
            if !plan.bodies.iter().any(|(known, _)| *known == format) {
                match plan.bodies_for(format, body) {
                    Ok(bodies) => plan.bodies.push((format, bodies)),
                    Err(message) => {
                        refused.push(format);
                        refusal.get_or_insert(message);
                        return false;
                    }
                }
            }
            let model = gemini_upstream_model(&attempt.upstream_model);
            let request = plan.request.as_ref();
            if format == EmbeddingFormat::Gemini && request.is_some_and(|r| r.exceeds(model)) {
                refusal.get_or_insert_with(|| format!("{model} reads only text"));
                return false;
            }
            true
        });
        match refusal {
            Some(message) if attempts.is_empty() => Err(invalid(message)),
            _ => Ok(plan),
        }
    }

    fn bodies_for(
        &mut self,
        format: EmbeddingFormat,
        body: &'a Value,
    ) -> Result<Vec<Cow<'a, Value>>, String> {
        let client = self.client_format();
        if client.is_native_to(format) {
            return Ok(vec![Cow::Borrowed(body)]);
        }
        let request = match self.request.take() {
            Some(request) => request,
            None => client.decode_request(body)?,
        };
        let bodies = format.encode_request(&request);
        self.request = Some(request);
        Ok(bodies?.into_iter().map(Cow::Owned).collect())
    }

    fn client_format(&self) -> EmbeddingFormat {
        match self.gemini {
            Some(_) => EmbeddingFormat::Gemini,
            None => EmbeddingFormat::Openai,
        }
    }
}

fn upstream_format(attempt: &MonoizeAttempt) -> EmbeddingFormat {
    match attempt.provider_type {
        ProviderType::Gemini => EmbeddingFormat::Gemini,
        // Another Monoize converts for its own channels.
        ProviderType::Urp => EmbeddingFormat::Openrouter,
        _ if attempt.chat_dialect == ChatDialect::OpenRouter => EmbeddingFormat::Openrouter,
        _ => EmbeddingFormat::Openai,
    }
}

impl JsonForwardEndpoint for EmbeddingForward<'_> {
    fn same_family(&self, provider: ProviderType) -> bool {
        self.gemini.is_some() == (provider == ProviderType::Gemini)
    }

    fn error_protocol(&self, provider: ProviderType) -> Option<Protocol> {
        match provider {
            ProviderType::Gemini => Some(Protocol::Gemini),
            _ => Some(Protocol::ChatCompletion),
        }
    }

    fn upstream_call(&self, attempt: &MonoizeAttempt) -> AppResult<UpstreamCall> {
        let format = upstream_format(attempt);
        let is_gemini = format == EmbeddingFormat::Gemini;
        let model = match is_gemini {
            true => gemini_upstream_model(&attempt.upstream_model),
            false => &attempt.upstream_model,
        };
        let planned = self.bodies.iter().find(|(known, _)| *known == format);
        let (_, planned) = planned.expect("only planned attempts are left");
        let bodies = planned.iter().map(|body| {
            let mut body = body.as_ref().clone();
            format.set_model(&mut body, model);
            body
        });
        let path = match (&self.gemini, &self.request) {
            _ if !is_gemini => "/v1/embeddings".into(),
            (Some(client), _) => {
                gemini_model_path_with_version(model, client.action, client.is_v1).into()
            }
            (None, Some(request)) if request.is_batch => {
                gemini_model_path(model, "batchEmbedContents").into()
            }
            (None, _) => gemini_model_path(model, "embedContent").into(),
        };
        Ok(UpstreamCall {
            path,
            bodies: bodies.collect(),
            answer: JsonKind::Vectors,
        })
    }

    fn join(&self, answers: Vec<Value>) -> Value {
        EmbeddingFormat::join_answers(answers)
    }

    fn downstream_body(&self, attempt: &MonoizeAttempt, mut upstream: Value) -> AppResult<Value> {
        let client = self.client_format();
        let format = upstream_format(attempt);
        if client.is_native_to(format) {
            if client != EmbeddingFormat::Gemini {
                client.set_model(&mut upstream, self.logical_model);
            }
            return Ok(upstream);
        }
        let request = self.request.as_ref();
        let request = request.expect("a converted attempt has a decoded request");
        let usage = read_usage(&upstream).map(|usage| usage.counts);
        format
            .decode_answer(request, upstream)
            .and_then(|vectors| {
                client.encode_answer(request, vectors, usage.as_ref(), self.logical_model)
            })
            .map_err(|message| {
                AppError::new(
                    StatusCode::BAD_GATEWAY,
                    "upstream_decode_error",
                    format!("cannot convert the embeddings of the upstream: {message}"),
                )
            })
    }
}
