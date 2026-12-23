use super::*;
use base64::Engine as _;
use std::borrow::Cow;

pub async fn create_embeddings(
    State(state): State<AppState>,
    uri: axum::http::Uri,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> AppResult<Response> {
    let state = state
        .with_client_wire(ProviderType::ChatCompletion, &uri, &headers)
        .for_request()
        .await;
    let mut auth = auth_tenant(&headers, &state).await?;

    auth.client_session_ids = crate::client_sessions::collect(&headers, body.as_object());
    let obj = body.as_object().ok_or_else(|| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "body must be object",
        )
    })?;

    let mut logical_model = obj
        .get("model")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::new(StatusCode::BAD_REQUEST, "invalid_request", "missing model"))?
        .to_string();
    apply_configured_model_redirects_to_model(&state, &mut logical_model, &auth);
    ensure_model_allowed(&auth, &logical_model)?;

    let input = obj.get("input").ok_or_else(|| {
        AppError::new(StatusCode::BAD_REQUEST, "invalid_request", "missing input")
    })?;
    if !is_valid_embeddings_input(input) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "input must be string or array of strings",
        ));
    }

    let encoding_format = match obj.get("encoding_format") {
        Some(value) => {
            let format = value.as_str().ok_or_else(|| {
                AppError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "encoding_format must be 'float' or 'base64'",
                )
            })?;
            if format != "float" && format != "base64" {
                return Err(AppError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "encoding_format must be 'float' or 'base64'",
                ));
            }
            format
        }
        None => "float",
    };

    let inputs = parse_openai_inputs(input)?;
    let estimated_input_tokens = estimate_embedding_input_tokens(&inputs);

    let max_multiplier = resolve_max_multiplier_header(&headers, &auth);
    let started_at = std::time::Instant::now();
    let routing_stub =
        build_embeddings_routing_stub(&logical_model, max_multiplier, body.get("service_tier"));
    let mut attempts = build_monoize_attempts(&state, &routing_stub, &auth).await?;
    attach_client_session_id(&mut attempts, extract_client_session_id(&headers), None);
    forward_json_attempts(
        JsonForward {
            state: &state,
            auth: &auth,
            headers: &headers,
            logical_model: &logical_model,
            started_at,
            capture: None,
        },
        attempts,
        &EmbeddingsForward {
            body: &body,
            logical_model: &logical_model,
            encoding_format,
            estimated_input_tokens,
        },
    )
    .await
}

pub(super) async fn forward_gemini_embeddings(
    state: &AppState,
    headers: &HeaderMap,
    auth: &crate::auth::AuthResult,
    model: String,
    is_batch: bool,
    body: &Value,
) -> AppResult<Response> {
    let obj = body.as_object().ok_or_else(|| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "body must be object",
        )
    })?;
    if is_batch {
        if !obj.get("requests").is_some_and(Value::is_array) {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "requests must be an array",
            ));
        }
    } else if !obj.get("content").is_some_and(Value::is_object) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "missing content",
        ));
    }

    let mut logical_model = model;
    apply_configured_model_redirects_to_model(state, &mut logical_model, auth);
    ensure_model_allowed(auth, &logical_model)?;

    let estimated_input_tokens = estimate_gemini_embedding_tokens(body, is_batch);
    let max_multiplier = resolve_max_multiplier_header(headers, auth);
    let started_at = std::time::Instant::now();
    let routing_stub = build_embeddings_routing_stub(&logical_model, max_multiplier, None);
    let mut attempts = build_monoize_attempts(state, &routing_stub, auth).await?;
    attach_client_session_id(&mut attempts, extract_client_session_id(headers), None);
    forward_json_attempts(
        JsonForward {
            state,
            auth,
            headers,
            logical_model: &logical_model,
            started_at,
            capture: None,
        },
        attempts,
        &GeminiEmbeddingsForward {
            body,
            is_batch,
            estimated_input_tokens,
        },
    )
    .await
}

fn parse_openai_inputs(input: &Value) -> AppResult<Vec<String>> {
    if let Some(text) = input.as_str() {
        return Ok(vec![text.to_string()]);
    }
    if let Some(items) = input.as_array() {
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let text = item.as_str().ok_or_else(|| {
                AppError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "input must be string or array of strings",
                )
            })?;
            out.push(text.to_string());
        }
        if out.is_empty() {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "input array must not be empty",
            ));
        }
        return Ok(out);
    }
    Err(AppError::new(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        "input must be string or array of strings",
    ))
}

fn estimate_embedding_input_tokens(texts: &[String]) -> u64 {
    let est: u64 = texts
        .iter()
        .map(|t| ((t.len() as u64).div_ceil(3)).max(1))
        .sum();
    est.max(1)
}

fn estimate_gemini_embedding_tokens(body: &Value, is_batch: bool) -> u64 {
    let mut texts = Vec::new();
    if is_batch {
        if let Some(requests) = body.get("requests").and_then(Value::as_array) {
            for req in requests {
                if let Some(content) = req.get("content")
                    && let Ok(text) = extract_gemini_content_text(content)
                {
                    texts.push(text);
                }
            }
        }
    } else if let Some(content) = body.get("content")
        && let Ok(text) = extract_gemini_content_text(content)
    {
        texts.push(text);
    }
    estimate_embedding_input_tokens(&texts)
}

fn estimated_embedding_usage(input_tokens: u64) -> urp::Usage {
    let mut extra_body = HashMap::new();
    extra_body.insert("total_tokens".to_string(), Value::from(input_tokens));
    urp::Usage {
        iterations: None,
        reported_token_counts: false,
        input_tokens,
        output_tokens: 0,
        input_details: None,
        output_details: None,
        extra_body,
    }
}

fn has_embedding_payload(upstream: &Value) -> bool {
    upstream.get("embedding").is_some()
        || upstream.get("embeddings").is_some()
        || upstream.get("data").is_some()
}

fn extract_gemini_usage(upstream: &Value) -> Option<urp::Usage> {
    let prompt_tokens = upstream
        .pointer("/usageMetadata/promptTokenCount")
        .and_then(Value::as_u64)?;
    let mut extra_body = HashMap::new();
    extra_body.insert("total_tokens".to_string(), Value::from(prompt_tokens));
    Some(urp::Usage {
        iterations: None,
        reported_token_counts: false,
        input_tokens: prompt_tokens,
        output_tokens: 0,
        input_details: None,
        output_details: None,
        extra_body,
    })
}

fn parse_embedding_values(value: &Value) -> Option<Vec<f64>> {
    let arr = value.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let n = item.as_f64()?;
        if !n.is_finite() {
            return None;
        }
        out.push(n);
    }
    Some(out)
}

fn encode_openai_embedding(values: Vec<f64>, encoding_format: &str) -> Value {
    if encoding_format == "base64" {
        let mut bytes = Vec::with_capacity(values.len() * 4);
        for v in values {
            bytes.extend_from_slice(&(v as f32).to_le_bytes());
        }
        return Value::String(base64::engine::general_purpose::STANDARD.encode(bytes));
    }
    Value::Array(
        values
            .into_iter()
            .filter_map(serde_json::Number::from_f64)
            .map(Value::Number)
            .collect(),
    )
}

fn build_gemini_single_request(
    model: &str,
    text: &str,
    dimensions: Option<u64>,
    task_type: Option<&Value>,
) -> Value {
    let mut req = Map::new();
    req.insert(
        "model".to_string(),
        Value::String(format!("models/{model}")),
    );
    req.insert(
        "content".to_string(),
        json!({ "parts": [{ "text": text }] }),
    );
    if let Some(dim) = dimensions {
        req.insert("outputDimensionality".to_string(), Value::from(dim));
    }
    if let Some(task) = task_type {
        req.insert("taskType".to_string(), task.clone());
    }
    Value::Object(req)
}

fn openai_to_gemini_upstream(
    openai_body: &Value,
    upstream_model: &str,
) -> AppResult<(Cow<'static, str>, Value)> {
    let input = openai_body.get("input").ok_or_else(|| {
        AppError::new(StatusCode::BAD_REQUEST, "invalid_request", "missing input")
    })?;
    let inputs = parse_openai_inputs(input)?;
    let model = gemini_upstream_model(upstream_model);
    let dimensions = openai_body.get("dimensions").and_then(Value::as_u64);
    let task_type = openai_body.get("task_type");
    if inputs.len() == 1 {
        let path = gemini_model_path(model, "embedContent");
        let body = build_gemini_single_request(model, &inputs[0], dimensions, task_type);
        Ok((Cow::Owned(path), body))
    } else {
        let path = gemini_model_path(model, "batchEmbedContents");
        let requests: Vec<Value> = inputs
            .iter()
            .map(|text| build_gemini_single_request(model, text, dimensions, task_type))
            .collect();
        Ok((Cow::Owned(path), json!({ "requests": requests })))
    }
}

fn gemini_to_openai_downstream(
    upstream: &Value,
    logical_model: &str,
    encoding_format: &str,
    fallback_prompt_tokens: u64,
) -> AppResult<Value> {
    let vectors: Vec<Vec<f64>> = if let Some(values) = upstream
        .get("embedding")
        .and_then(|e| e.get("values"))
        .and_then(parse_embedding_values)
    {
        vec![values]
    } else if let Some(items) = upstream.get("embeddings").and_then(Value::as_array) {
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let values = item
                .get("values")
                .and_then(parse_embedding_values)
                .ok_or_else(|| {
                    AppError::new(
                        StatusCode::BAD_GATEWAY,
                        "upstream_decode_error",
                        "invalid Gemini batch embeddings response",
                    )
                })?;
            out.push(values);
        }
        out
    } else {
        return Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            "upstream_decode_error",
            "missing embedding values in Gemini response",
        ));
    };

    let prompt_tokens = upstream
        .pointer("/usageMetadata/promptTokenCount")
        .and_then(Value::as_u64)
        .unwrap_or(fallback_prompt_tokens);
    let data: Vec<Value> = vectors
        .into_iter()
        .enumerate()
        .map(|(index, values)| {
            json!({
                "object": "embedding",
                "index": index,
                "embedding": encode_openai_embedding(values, encoding_format),
            })
        })
        .collect();
    Ok(json!({
        "object": "list",
        "data": data,
        "model": logical_model,
        "usage": {
            "prompt_tokens": prompt_tokens,
            "total_tokens": prompt_tokens,
        }
    }))
}

fn extract_gemini_content_text(content: &Value) -> AppResult<String> {
    let parts = content
        .get("parts")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "content.parts must be an array",
            )
        })?;
    let mut texts = Vec::with_capacity(parts.len());
    for part in parts {
        if let Some(t) = part.get("text").and_then(Value::as_str) {
            texts.push(t);
        }
    }
    Ok(texts.join("\n"))
}

fn gemini_to_openai_upstream(
    gemini_body: &Value,
    is_batch: bool,
    upstream_model: &str,
) -> AppResult<(Cow<'static, str>, Value)> {
    let mut out = Map::new();
    out.insert(
        "model".to_string(),
        Value::String(upstream_model.to_string()),
    );
    if is_batch {
        let requests = gemini_body
            .get("requests")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                AppError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "requests must be an array",
                )
            })?;
        let mut inputs = Vec::with_capacity(requests.len());
        let mut dim: Option<u64> = None;
        for req in requests {
            let content = req.get("content").ok_or_else(|| {
                AppError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "each request must include content",
                )
            })?;
            inputs.push(Value::String(extract_gemini_content_text(content)?));
            if dim.is_none() {
                dim = req.get("outputDimensionality").and_then(Value::as_u64);
            }
        }
        out.insert("input".to_string(), Value::Array(inputs));
        if let Some(d) = dim {
            out.insert("dimensions".to_string(), Value::from(d));
        }
    } else {
        let content = gemini_body.get("content").ok_or_else(|| {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "missing content",
            )
        })?;
        out.insert(
            "input".to_string(),
            Value::String(extract_gemini_content_text(content)?),
        );
        if let Some(d) = gemini_body
            .get("outputDimensionality")
            .and_then(Value::as_u64)
        {
            out.insert("dimensions".to_string(), Value::from(d));
        }
    }
    Ok((Cow::Borrowed("/v1/embeddings"), Value::Object(out)))
}

fn openai_to_gemini_downstream(upstream: &Value, is_batch: bool) -> AppResult<Value> {
    let data = upstream
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AppError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_decode_error",
                "missing data array in embeddings response",
            )
        })?;
    let mut items: Vec<(usize, Value)> = Vec::with_capacity(data.len());
    for (fallback_idx, item) in data.iter().enumerate() {
        let idx = item
            .get("index")
            .and_then(Value::as_u64)
            .map(|i| i as usize)
            .unwrap_or(fallback_idx);
        let values = item.get("embedding").cloned().ok_or_else(|| {
            AppError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_decode_error",
                "missing embedding vector in response item",
            )
        })?;
        items.push((idx, values));
    }
    items.sort_by_key(|(idx, _)| *idx);
    if is_batch {
        let embeddings: Vec<Value> = items
            .into_iter()
            .map(|(_, values)| json!({ "values": values }))
            .collect();
        Ok(json!({ "embeddings": embeddings }))
    } else {
        let (_, values) = items.into_iter().next().ok_or_else(|| {
            AppError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_decode_error",
                "empty embeddings response",
            )
        })?;
        Ok(json!({ "embedding": { "values": values } }))
    }
}

/// OpenAI `/v1/embeddings` downstream supporting OpenAI-compatible and Gemini upstreams.
struct EmbeddingsForward<'a> {
    body: &'a Value,
    logical_model: &'a str,
    encoding_format: &'a str,
    estimated_input_tokens: u64,
}

impl JsonForwardEndpoint for EmbeddingsForward<'_> {
    fn same_family(&self, provider: ProviderType) -> bool {
        provider != ProviderType::Gemini
    }

    fn upstream_request(&self, attempt: &MonoizeAttempt) -> AppResult<(Cow<'static, str>, Value)> {
        if attempt.provider_type == ProviderType::Gemini {
            return openai_to_gemini_upstream(self.body, &attempt.upstream_model);
        }
        let mut body = self.body.clone();
        if let Some(object) = body.as_object_mut() {
            object.insert(
                "model".to_string(),
                Value::String(attempt.upstream_model.clone()),
            );
        }
        Ok((Cow::Borrowed("/v1/embeddings"), body))
    }

    fn parse_usage(&self, upstream: &Value) -> Option<urp::Usage> {
        parse_usage_from_embeddings_object(upstream)
            .or_else(|| extract_gemini_usage(upstream))
            .or_else(|| {
                has_embedding_payload(upstream)
                    .then(|| estimated_embedding_usage(self.estimated_input_tokens))
            })
    }

    fn downstream_body(&self, attempt: &MonoizeAttempt, mut upstream: Value) -> AppResult<Value> {
        if attempt.provider_type == ProviderType::Gemini {
            return gemini_to_openai_downstream(
                &upstream,
                self.logical_model,
                self.encoding_format,
                self.estimated_input_tokens,
            );
        }
        if let Some(object) = upstream.as_object_mut() {
            object.insert(
                "model".to_string(),
                Value::String(self.logical_model.to_string()),
            );
        }
        Ok(upstream)
    }
}

/// Gemini `:embedContent` / `:batchEmbedContents` downstream supporting Gemini and OpenAI upstreams.
struct GeminiEmbeddingsForward<'a> {
    body: &'a Value,
    is_batch: bool,
    estimated_input_tokens: u64,
}

impl JsonForwardEndpoint for GeminiEmbeddingsForward<'_> {
    fn same_family(&self, provider: ProviderType) -> bool {
        provider == ProviderType::Gemini
    }

    fn upstream_request(&self, attempt: &MonoizeAttempt) -> AppResult<(Cow<'static, str>, Value)> {
        if attempt.provider_type == ProviderType::Gemini {
            let model = gemini_upstream_model(&attempt.upstream_model);
            let mut body = self.body.clone();
            if self.is_batch {
                if let Some(requests) = body.get_mut("requests").and_then(Value::as_array_mut) {
                    for req in requests {
                        if let Some(obj) = req.as_object_mut() {
                            obj.insert(
                                "model".to_string(),
                                Value::String(format!("models/{model}")),
                            );
                        }
                    }
                }
                let path = gemini_model_path(model, "batchEmbedContents");
                return Ok((Cow::Owned(path), body));
            }
            if let Some(obj) = body.as_object_mut() {
                obj.insert(
                    "model".to_string(),
                    Value::String(format!("models/{model}")),
                );
            }
            let path = gemini_model_path(model, "embedContent");
            return Ok((Cow::Owned(path), body));
        }
        gemini_to_openai_upstream(self.body, self.is_batch, &attempt.upstream_model)
    }

    fn parse_usage(&self, upstream: &Value) -> Option<urp::Usage> {
        parse_usage_from_embeddings_object(upstream)
            .or_else(|| extract_gemini_usage(upstream))
            .or_else(|| {
                has_embedding_payload(upstream)
                    .then(|| estimated_embedding_usage(self.estimated_input_tokens))
            })
    }

    fn downstream_body(&self, attempt: &MonoizeAttempt, upstream: Value) -> AppResult<Value> {
        if attempt.provider_type == ProviderType::Gemini {
            return Ok(upstream);
        }
        openai_to_gemini_downstream(&upstream, self.is_batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openai_single_to_gemini_and_back_float() {
        let req = json!({
            "model": "gemini-embedding-001",
            "input": "hello world",
            "dimensions": 768
        });
        let (path, body) = openai_to_gemini_upstream(&req, "models/gemini-embedding-001").unwrap();
        assert_eq!(
            path.as_ref(),
            "/v1beta/models/gemini-embedding-001:embedContent"
        );
        assert_eq!(body["model"], "models/gemini-embedding-001");
        assert_eq!(body["outputDimensionality"], 768);
        assert_eq!(body["content"]["parts"][0]["text"], "hello world");

        let upstream = json!({
            "embedding": { "values": [0.25, -0.5, 1.0] },
            "usageMetadata": { "promptTokenCount": 3 }
        });
        let out = gemini_to_openai_downstream(&upstream, "my-embed", "float", 7).unwrap();
        assert_eq!(out["object"], "list");
        assert_eq!(out["model"], "my-embed");
        assert_eq!(out["data"][0]["index"], 0);
        assert_eq!(out["data"][0]["embedding"], json!([0.25, -0.5, 1.0]));
        assert_eq!(out["usage"]["prompt_tokens"], 3);
        assert_eq!(out["usage"]["total_tokens"], 3);
    }

    #[test]
    fn openai_batch_to_gemini_and_back_base64() {
        let req = json!({
            "model": "gemini-embedding-001",
            "input": ["alpha", "beta"],
            "encoding_format": "base64"
        });
        let (path, body) = openai_to_gemini_upstream(&req, "gemini-embedding-001").unwrap();
        assert_eq!(
            path.as_ref(),
            "/v1beta/models/gemini-embedding-001:batchEmbedContents"
        );
        assert_eq!(body["requests"].as_array().unwrap().len(), 2);

        let upstream = json!({
            "embeddings": [
                { "values": [1.0] },
                { "values": [2.0] }
            ]
        });
        let est = estimate_embedding_input_tokens(&["alpha".to_string(), "beta".to_string()]);
        assert!(est >= 2);
        let out =
            gemini_to_openai_downstream(&upstream, "gemini-embedding-001", "base64", est).unwrap();
        assert_eq!(out["data"].as_array().unwrap().len(), 2);
        assert_eq!(out["usage"]["prompt_tokens"], est);
        assert_eq!(out["usage"]["total_tokens"], est);
        assert!(has_embedding_payload(&upstream));
        assert!(!has_embedding_payload(
            &json!({ "error": { "message": "oops" } })
        ));
        let b64_0 = out["data"][0]["embedding"].as_str().unwrap();
        let bytes_0 = base64::engine::general_purpose::STANDARD
            .decode(b64_0)
            .unwrap();
        assert_eq!(f32::from_le_bytes(bytes_0.try_into().unwrap()), 1.0);
    }

    #[test]
    fn gemini_single_and_batch_to_openai_and_back() {
        let single_req = json!({
            "content": { "parts": [{ "text": "hi" }, { "text": "there" }] },
            "outputDimensionality": 512
        });
        let (path, body) =
            gemini_to_openai_upstream(&single_req, false, "text-embedding-3-small").unwrap();
        assert_eq!(path.as_ref(), "/v1/embeddings");
        assert_eq!(body["input"], "hi\nthere");
        assert_eq!(body["dimensions"], 512);

        let oai_single_resp = json!({
            "data": [{ "index": 0, "embedding": [0.1, 0.2] }]
        });
        let gem_single = openai_to_gemini_downstream(&oai_single_resp, false).unwrap();
        assert_eq!(gem_single["embedding"]["values"], json!([0.1, 0.2]));

        let batch_req = json!({
            "requests": [
                { "content": { "parts": [{ "text": "a" }] } },
                { "content": { "parts": [{ "text": "b" }] } }
            ]
        });
        let (_, batch_body) =
            gemini_to_openai_upstream(&batch_req, true, "text-embedding-3-small").unwrap();
        assert_eq!(batch_body["input"], json!(["a", "b"]));

        let oai_batch_resp = json!({
            "data": [
                { "index": 1, "embedding": [0.3] },
                { "index": 0, "embedding": [0.1] }
            ]
        });
        let gem_batch = openai_to_gemini_downstream(&oai_batch_resp, true).unwrap();
        assert_eq!(gem_batch["embeddings"][0]["values"], json!([0.1]));
        assert_eq!(gem_batch["embeddings"][1]["values"], json!([0.3]));
    }
}
