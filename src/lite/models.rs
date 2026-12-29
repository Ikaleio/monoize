use axum::Json;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use monoize_core::config::ProviderType;
use monoize_core::error::{AppError, AppResult, append_forwarded_headers};
use monoize_core::monoize_routing::{MonoizeChannel, MonoizeProvider, MonoizeRuntimeConfig};
use monoize_core::{bounded_response, upstream};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

/// A single transparent route with no local catalog. Credentials are per request.
pub struct ModelListUpstream {
    channel: MonoizeChannel,
    client: reqwest::Client,
    timeout: Duration,
}

impl ModelListUpstream {
    pub(super) fn compile(
        providers: &[MonoizeProvider],
        runtime: &MonoizeRuntimeConfig,
        proxy: Option<&str>,
        advertised: bool,
    ) -> Result<Option<Arc<Self>>, String> {
        // Never fan a caller's credential out to multiple origins or bypass a local model policy.
        let [provider] = providers else {
            return Ok(None);
        };
        let [channel] = provider.channels.as_slice() else {
            return Ok(None);
        };
        let [(pattern, entry)] = channel.wildcard_models.as_slice() else {
            return Ok(None);
        };
        if !provider.enabled
            || !channel.enabled
            || advertised
            || !runtime.codex_model_ids.is_empty()
            || !runtime.global_model_redirects.is_empty()
            || !channel.forward_client_key
            || !channel.models.is_empty()
            || pattern != "*"
            || entry.redirect.is_some()
        {
            return Ok(None);
        }
        let client =
            monoize_core::http_clients::discovery_client(&channel.egress().or_proxy(proxy))?;
        Ok(Some(Arc::new(Self {
            channel: channel.clone(),
            client,
            timeout: Duration::from_millis(runtime.request_timeout(provider)),
        })))
    }

    pub(crate) fn is_gemini(&self) -> bool {
        self.channel.provider_type == ProviderType::Gemini
    }

    pub(crate) async fn fetch(
        &self,
        key: &str,
        headers: &HeaderMap,
        uri: &Uri,
    ) -> AppResult<Response> {
        let request = monoize_core::handlers::routing::model_list_request(
            &self.client,
            &self.channel,
            key,
            headers,
            uri,
        )
        .map_err(|_| failed("invalid upstream model list request"))?;
        let response = if self.is_gemini() && uri.path().ends_with("/v1/models") {
            match monoize_core::gemini_models::fetch(request, self.timeout).await? {
                monoize_core::gemini_models::Catalog::Complete(headers, list) => {
                    return Ok(finish(
                        gemini_list(list)?,
                        upstream::forwarded_response_headers(&headers),
                    ));
                }
                monoize_core::gemini_models::Catalog::Upstream(response) => response,
            }
        } else {
            request
                .timeout(self.timeout)
                .send()
                .await
                .map_err(|_| failed("could not fetch upstream model list"))?
        };
        let status = response.status();
        let mut forwarded = upstream::forwarded_response_headers(response.headers());
        for name in [header::CONTENT_TYPE, header::ETAG] {
            if let Some(value) = response.headers().get(&name)
                && !upstream::connection_nominates(response.headers(), name.as_str())
            {
                forwarded.push((name, value.clone()));
            }
        }
        let body = bounded_response::read_upstream_discovery_body(response)
            .await
            .map_err(|_| failed("could not read upstream model list"))?;
        let result = (status, axum::body::Body::from(body)).into_response();
        Ok(finish(result, forwarded))
    }
}

fn finish(mut result: Response, forwarded: monoize_core::error::ForwardedHeaders) -> Response {
    append_forwarded_headers(&mut result, forwarded);
    result.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("private, no-store"),
    );
    result
}

fn failed(message: &'static str) -> AppError {
    AppError::new(StatusCode::BAD_GATEWAY, "upstream_fetch_failed", message)
}

fn gemini_list(mut list: Value) -> AppResult<Response> {
    let invalid = || failed("invalid Gemini model list");
    let models = list
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    let mut data = Vec::with_capacity(models.len());
    for model in models {
        let name = model
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        let id = name.strip_prefix("models/").unwrap_or(name);
        data.push(json!({"id":id,"object":"model","owned_by":"google","created":0}));
    }
    list["object"] = json!("list");
    list["data"] = Value::Array(data);
    Ok(Json(list).into_response())
}
