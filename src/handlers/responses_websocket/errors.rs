use super::*;

#[derive(Debug)]
pub(super) struct WsErrorBody {
    pub(super) status: u16,
    pub(super) error_type: String,
    pub(super) code: String,
    pub(super) message: String,
    /// `None` omits `param`; `Some(None)` renders an explicit `null`.
    pub(super) param: Option<Option<String>>,
    /// SE1d `FWD`: allowlisted upstream headers of a relayed error.
    pub(super) headers: Option<Map<String, Value>>,
}

#[derive(Debug)]
pub(super) struct WsError(Box<WsErrorBody>);

impl std::ops::Deref for WsError {
    type Target = WsErrorBody;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl WsError {
    pub(super) fn new(
        status: u16,
        code: &str,
        message: impl Into<String>,
        param: Option<&str>,
    ) -> Self {
        Self(Box::new(WsErrorBody {
            status,
            error_type: default_error_type(status).to_string(),
            code: code.to_string(),
            message: message.into(),
            param: Some(param.map(str::to_string)),
            headers: None,
        }))
    }

    pub(super) fn invalid(message: impl Into<String>) -> Self {
        Self::new(400, "invalid_websocket_event", message, None)
    }

    pub(super) fn invalid_request(message: &str, param: &str) -> Self {
        Self::new(400, "invalid_request", message, Some(param))
    }

    pub(super) fn previous_response_not_found(id: &str) -> Self {
        Self::new(
            400,
            "previous_response_not_found",
            format!("Previous response with id '{id}' not found."),
            Some("previous_response_id"),
        )
    }

    pub(super) fn connection_limit(quota: &str) -> Self {
        Self::new(
            400,
            "websocket_connection_limit_reached",
            format!(
                "Responses websocket connection limit reached ({quota}). Create a new websocket connection to continue."
            ),
            None,
        )
    }

    pub(super) fn history_limit() -> Self {
        Self::new(
            400,
            "websocket_history_limit_exceeded",
            "WebSocket continuation history limit exceeded",
            Some("input"),
        )
    }

    pub(super) fn parser_limit() -> Self {
        Self::new(
            502,
            "websocket_sse_limit_exceeded",
            "upstream SSE frame exceeded the WebSocket bridge limit",
            None,
        )
    }

    pub(super) fn from_app(err: &AppError) -> Self {
        let status = err.upstream_status.unwrap_or(err.status.as_u16());
        let param = err.upstream_param.clone().or_else(|| err.param.clone());
        // Monoize's own errors always carry `param`; a relayed upstream error
        // keeps the presence or absence the upstream chose.
        let relayed = err.upstream_status.is_some() || err.reported_error.is_reported();
        Self(Box::new(WsErrorBody {
            status,
            error_type: err
                .upstream_type
                .clone()
                .unwrap_or_else(|| err.error_type.clone()),
            code: err.openai_code().to_owned(),
            message: err.message.clone(),
            param: (param.is_some() || err.has_null_param() || !relayed).then_some(param),
            headers: header_object(&err.forwarded_headers),
        }))
    }

    /// WS12c: a native `{"error":{...}}` body or a flat SSE `error` event.
    pub(super) fn from_error_value(
        value: &Value,
        http_status: Option<u16>,
        headers: Option<Map<String, Value>>,
    ) -> Self {
        let error = value
            .get("error")
            .filter(|error| error.is_object())
            .unwrap_or(value);
        let text = |key: &str| error.get(key).and_then(Value::as_str).map(str::to_string);
        let error_type = text("type").filter(|kind| kind != "error");
        let status = http_status
            .or_else(|| frame_status(value))
            .or_else(|| frame_status(error))
            .unwrap_or_else(|| status_for_error_type(error_type.as_deref()));
        Self(Box::new(WsErrorBody {
            status,
            error_type: error_type.unwrap_or_else(|| default_error_type(status).to_string()),
            code: text("code").unwrap_or_else(|| default_error_type(status).to_string()),
            message: text("message").unwrap_or_else(|| "upstream error".to_string()),
            param: error
                .get("param")
                .map(|param| param.as_str().map(str::to_string)),
            headers: headers.or_else(|| error.get("headers").and_then(Value::as_object).cloned()),
        }))
    }

    pub(super) fn frame(self) -> Value {
        let body = *self.0;
        let mut error = Map::new();
        error.insert("type".into(), Value::String(body.error_type));
        error.insert("code".into(), Value::String(body.code));
        error.insert("message".into(), Value::String(body.message));
        if let Some(param) = body.param {
            error.insert("param".into(), param.map_or(Value::Null, Value::String));
        }
        if let Some(headers) = body.headers {
            error.insert("headers".into(), Value::Object(headers));
        }
        json!({
            "type": "error",
            "status": body.status,
            "error": Value::Object(error),
        })
    }
}

fn frame_status(value: &Value) -> Option<u16> {
    value
        .get("status")
        .and_then(Value::as_u64)
        .and_then(|status| u16::try_from(status).ok())
}

/// Renders allowlisted headers as the `headers` member of a WebSocket error.
fn header_object(
    headers: &[(axum::http::HeaderName, axum::http::HeaderValue)],
) -> Option<Map<String, Value>> {
    let mut object = Map::new();
    for (name, value) in headers {
        if let Ok(value) = value.to_str() {
            object
                .entry(name.as_str())
                .or_insert_with(|| Value::String(value.to_owned()));
        }
    }
    (!object.is_empty()).then_some(object)
}

/// Allowlisted headers of a non-success pipeline response.
pub(super) fn response_header_object(response: &Response) -> Option<Map<String, Value>> {
    header_object(&crate::upstream::forwarded_response_headers(
        response.headers(),
    ))
}

fn default_error_type(status: u16) -> &'static str {
    if (400..500).contains(&status) {
        "invalid_request_error"
    } else {
        "server_error"
    }
}

fn status_for_error_type(error_type: Option<&str>) -> u16 {
    match error_type {
        Some("invalid_request_error") => 400,
        Some("authentication_error") => 401,
        Some("permission_error") => 403,
        Some("not_found_error") => 404,
        Some("rate_limit_error") => 429,
        _ => 500,
    }
}
