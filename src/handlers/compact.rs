use super::*;
use crate::monoize_routing::MonoizeModelEntry;

const OPENAI_COMPACT_SUFFIX: &str = "-openai-compact";

pub(crate) fn classify_openai_compact_scheme(models: &[String]) -> (&'static str, Vec<String>) {
    let set: HashSet<&str> = models.iter().map(String::as_str).collect();
    let mut compact_models: Vec<String> = models
        .iter()
        .filter(|id| {
            id.strip_suffix(OPENAI_COMPACT_SUFFIX)
                .is_some_and(|base| !base.is_empty() && set.contains(base))
        })
        .cloned()
        .collect();
    compact_models.sort();
    let scheme = if compact_models.is_empty() {
        "same_model"
    } else {
        "openai_compact_sibling"
    };
    (scheme, compact_models)
}

fn compact_wire_model(
    models: &HashMap<String, MonoizeModelEntry>,
    logical_model: &str,
    selected_upstream: &str,
) -> String {
    if logical_model.ends_with(OPENAI_COMPACT_SUFFIX) {
        return selected_upstream.to_owned();
    }
    let redirected = (selected_upstream != logical_model).then_some(selected_upstream);
    for base in std::iter::once(logical_model).chain(redirected) {
        let sibling = if base.ends_with(OPENAI_COMPACT_SUFFIX) {
            base.to_owned()
        } else {
            format!("{base}{OPENAI_COMPACT_SUFFIX}")
        };
        if let Some(entry) = models.get(&sibling) {
            return resolve_upstream_model(&sibling, entry);
        }
    }
    selected_upstream.to_owned()
}

struct CompactRequest {
    auth: crate::auth::AuthResult,
    logical_model: String,
    body: Value,
    routing_request: Option<Box<urp::UrpRequest>>,
    request_id: Option<String>,
    request_ip: Option<String>,
    started_at: Instant,
    capture: RequestCaptureContext,
}

struct CompactExecution<'a> {
    state: &'a AppState,
    request: CompactRequest,
}

pub async fn compact_response(
    State(state): State<AppState>,
    request: Request,
) -> AppResult<Response> {
    let state = state
        .with_client_wire(ProviderType::Responses, request.uri(), request.headers())
        .for_request()
        .await;
    let (request, attempts) = prepare_compact_request(&state, request).await?;
    let _pending_request_log_guard = insert_pending_request_log(
        &state,
        &request.auth,
        &request.logical_model,
        false,
        request.request_id.as_deref(),
        request.request_ip.as_deref(),
        request.started_at,
    )
    .await?;
    let mut execution = CompactExecution {
        state: &state,
        request,
    };
    // request_routes is pinned by the same request snapshot as the base-model
    // projection. Only the wire name changes, never the pricing key or multiplier.
    let catalog = request_catalog(&state).await?;
    let mut driver = AttemptDriver::new(attempts);
    while let Some(mut slot) = driver.next(&state).await {
        let attempt = &mut slot.attempt;
        let models = catalog
            .channel_models(&attempt.provider_id, &attempt.channel_id)
            .expect("a projected Channel belongs to the request catalog");
        let wire_model =
            compact_wire_model(models, &attempt.logical_model, &attempt.upstream_model);
        let request = &mut execution.request;
        request.body["model"] = Value::String(wire_model.clone());
        let retain_body = !slot.position.final_slot || request.capture.session.is_some();
        let result = call_json_attempt(
            &state,
            attempt,
            "/v1/responses/compact",
            &mut request.body,
            retain_body,
        )
        .await;
        execution.capture_attempt(&slot, &wire_model, &result).await;
        match result {
            Ok((value, headers, _)) => {
                execution.request.body = Value::Null;
                let mut response = execution
                    .accept(&slot.attempt, &wire_model, value, driver.tried_providers)
                    .await;
                match &mut response {
                    Ok(response) => crate::error::append_forwarded_headers(response, headers),
                    Err(error) => error.forwarded_headers = headers,
                }
                return response;
            }
            Err(error) => {
                let failure = error.classify(&state).await;
                driver
                    .fail(&state, slot, &failure.error, failure.class)
                    .await;
            }
        }
    }
    let error = driver.exhausted_error(
        &execution.request.logical_model,
        DownstreamProtocol::Responses,
    );
    spawn_request_log_error(
        execution.state,
        &execution.request.auth,
        driver.last_failed_attempt.as_ref(),
        execution.log_context(),
        &error,
        driver.tried_providers,
    );
    execution.request.capture.persist(None, true).await;
    Err(error)
}

async fn prepare_compact_request(
    state: &AppState,
    request: Request,
) -> AppResult<(CompactRequest, Vec<MonoizeAttempt>)> {
    let headers = request.headers().clone();
    let mut auth = auth_tenant(&headers, state).await?;
    let crate::payload::JsonBody(mut body) =
        crate::payload::JsonBody::from_request(request, state).await?;
    auth.client_session_ids = crate::client_sessions::collect(&headers, body.as_object());
    let request_id = extract_request_id(&headers);
    // Capture the received body before redirects; skip its clone when capture is off.
    let capture_session = state
        .request_capture
        .maybe_start_session(
            &state.monoize_runtime,
            &auth,
            request_id.clone(),
            DownstreamProtocol::Responses.into(),
            false,
        )
        .await;
    let raw_input = Arc::new(if capture_session.is_some() {
        body.clone()
    } else {
        Value::Null
    });
    let mut logical_model = compact_request_model(&body)?;
    apply_configured_model_redirects_to_model(state, &mut logical_model, &auth);
    ensure_model_allowed(&auth, &logical_model)?;
    body["model"] = Value::String(logical_model.clone());
    let max_multiplier = resolve_max_multiplier_header(&headers, &auth);
    let routing_request = urp::decode::openai_responses::decode_request(&body)
        .map_err(|message| AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message))?;
    let routing_stub = build_routing_stub(&routing_request, max_multiplier);
    let mut attempts = build_compact_attempts(state, &routing_stub, &auth).await?;
    if attempts.is_empty() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "provider_type_not_supported",
            format!("model '{logical_model}' has no Responses provider"),
        ));
    }
    attach_client_session_id(
        &mut attempts,
        extract_client_session_id(&headers),
        Some(&routing_request),
    );
    let routing_request = capture_session
        .is_some()
        .then_some(routing_request)
        .map(Box::new);
    // Keep just one sanitized native body for retries. Never re-encode through URP.
    urp::decode::remove_untrusted_internal_keys(&mut body);
    let object = body.as_object_mut().expect("validated compact request");
    object.remove("max_multiplier");
    object.remove("previous_response_id");
    object.remove("conversation");
    object.insert("store".to_string(), Value::Bool(false));
    ensure_balance_before_forward_for_attempts(state, &auth, &attempts).await?;
    Ok((
        CompactRequest {
            auth,
            logical_model,
            body,
            routing_request,
            request_id,
            request_ip: extract_client_ip(&headers),
            started_at: Instant::now(),
            capture: RequestCaptureContext {
                raw_input,
                session: capture_session,
            },
        },
        attempts,
    ))
}

fn compact_request_model(body: &Value) -> AppResult<String> {
    let body = body.as_object().ok_or_else(|| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "body must be object",
        )
    })?;
    if body.get("stream").and_then(Value::as_bool) == Some(true) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "responses compact does not support streaming",
        ));
    }
    if body
        .get("previous_response_id")
        .is_some_and(|value| !value.is_null())
    {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "responses compact does not accept external previous_response_id; pass input directly",
        )
        .with_param("previous_response_id"));
    }
    if body
        .get("conversation")
        .is_some_and(|value| !value.is_null())
    {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "responses compact does not accept external conversation; pass input directly",
        )
        .with_param("conversation"));
    }
    if !body.contains_key("input") {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "compact requires input",
        ));
    }
    body.get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|model| !model.is_empty() && !crate::payload::has_large_text(model))
        .map(str::to_string)
        .ok_or_else(|| AppError::new(StatusCode::BAD_REQUEST, "invalid_request", "missing model"))
}

impl CompactExecution<'_> {
    async fn capture_attempt(
        &self,
        slot: &AttemptSlot,
        wire_model: &str,
        result: &Result<upstream::JsonResponse, JsonCallError>,
    ) {
        let request = &self.request;
        let Some(session) = request.capture.session.as_ref() else {
            return;
        };
        let attempt = &slot.attempt;
        let (downstream_response, error) = match result {
            Ok((value, _, _)) => (Some(value.clone()), None),
            Err(JsonCallError::Local(_)) => return,
            Err(JsonCallError::Upstream(error)) => (
                None,
                Some(json!({
                    "message": error.message,
                    "code": error.code,
                    "status": error.status.map(|status| status.as_u16()),
                })),
            ),
        };
        session
            .push_attempt(crate::request_capture::build_attempt_dump(
                crate::request_capture::AttemptDumpInput {
                    attempt_number: slot.position.attempt_number,
                    provider_id: &attempt.provider_id,
                    channel_id: Some(&attempt.channel_id),
                    provider_type: attempt.provider_type,
                    logical_model: &request.logical_model,
                    upstream_model: wire_model,
                    upstream_path: "/v1/responses/compact",
                    raw_input: request.capture.raw_input.as_ref().clone(),
                    transformed_urp_request: request.routing_request.as_deref(),
                    upstream_request: request.body.clone(),
                    downstream_response,
                    reconstructed_urp_response: None,
                    downstream_sse_frames: None,
                    // RCD-D3b: compact passthrough applies no URP transforms.
                    transform_chain: json!([]),
                    error,
                },
            ))
            .await;
    }

    async fn accept(
        &self,
        attempt: &MonoizeAttempt,
        wire_model: &str,
        value: Value,
        tried: Vec<TriedProvider>,
    ) -> AppResult<Response> {
        let request = &self.request;
        update_pending_channel_info(self.state, &request.auth, attempt, self.log_context()).await;
        let usage = parse_usage_from_responses_object(&value);
        if usage.is_none() && missing_usage_rejects(&request.auth, attempt) {
            return Err(self
                .finish_error(attempt, missing_usage_error(), tried)
                .await);
        }
        let upstream_response_model = mismatched_upstream_response_model(
            wire_model,
            value.get("model").and_then(Value::as_str).unwrap_or(""),
        );
        mark_channel_success(self.state, attempt).await;
        refresh_channel_affinity(self.state, attempt).await;
        let settled_usage = match usage.as_ref() {
            Some(usage) => crate::settlement::SettledUsage::Reported(usage),
            None => crate::settlement::SettledUsage::MissingFree,
        };
        let charged = maybe_charge_settled(
            self.state,
            &request.auth,
            attempt,
            &request.logical_model,
            SettlementRequest {
                usage: settled_usage,
                output: None,
                response_service_tier: response_service_tier(&value),
                inference_geo: response_inference_geo(&value),
            },
            request.request_id.as_deref(),
        )
        .await;
        // The upstream already answered: a settlement failure only degrades the log row.
        match charged {
            Ok(charge) => spawn_request_log(
                self.state,
                &request.auth,
                attempt,
                self.log_context(),
                RequestLogSuccess {
                    usage: usage.clone(),
                    charge_nano_usd: charge.charge_nano_usd,
                    billing_breakdown_json: charge.billing_breakdown,
                    ttfb_ms: None,
                    ttft_ms: None,
                    stream_terminal_diagnostics: None,
                    tried_providers: tried,
                    client_gone: false,
                    upstream_response_model,
                    upstream_dispatch: None,
                },
            ),
            Err(error) => spawn_request_log_settlement_error(
                self.state,
                &request.auth,
                attempt,
                self.log_context(),
                &error,
                usage.as_ref(),
                tried,
            ),
        }
        request.capture.persist(usage.as_ref(), false).await;
        Ok(crate::payload::json_response(value))
    }

    async fn finish_error(
        &self,
        attempt: &MonoizeAttempt,
        error: AppError,
        tried: Vec<TriedProvider>,
    ) -> AppError {
        spawn_request_log_error(
            self.state,
            &self.request.auth,
            Some(attempt),
            self.log_context(),
            &error,
            tried,
        );
        self.request.capture.persist(None, false).await;
        error
    }

    fn log_context(&self) -> RequestLogContext<'_> {
        RequestLogContext {
            model: &self.request.logical_model,
            is_stream: false,
            started_at: self.request.started_at,
            request_id: self.request.request_id.as_deref(),
            request_ip: self.request.request_ip.as_deref(),
            reasoning_effort: None,
        }
    }
}
