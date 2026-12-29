use super::*;

/// An error frame, whose `error` object is the one of an HTTP body.
#[derive(Debug)]
pub(super) struct WsError {
    status: u16,
    error: Box<Map<String, Value>>,
}

impl WsError {
    pub(super) fn new(
        status: u16,
        code: &str,
        message: impl Into<String>,
        param: Option<&str>,
    ) -> Self {
        let error = [
            ("type", default_error_type(status).into()),
            ("code", code.into()),
            ("message", message.into().into()),
            ("param", param.into()),
        ];
        let error = error.map(|(name, value): (_, Value)| (name.to_owned(), value));
        Self {
            status,
            error: Box::new(Map::from_iter(error)),
        }
    }

    pub(super) fn code(&self) -> Option<&str> {
        self.error.get("code")?.as_str()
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
        let (status, body) = error_body(DownstreamProtocol::Responses, err, None);
        let headers = header_object(&err.forwarded_headers);
        Self::from_error_value(&body, Some(status.as_u16()), headers)
    }

    /// WS12c: a native `{"error":{...}}` body or a flat SSE `error` event.
    pub(super) fn from_error_value(
        value: &Value,
        http_status: Option<u16>,
        headers: Option<Map<String, Value>>,
    ) -> Self {
        let mut error = match value.get("error") {
            Some(Value::Object(error)) => error.clone(),
            _ => {
                let member = |name: &str| Some((name.to_owned(), value.get(name)?.clone()));
                let members = ["code", "message", "param", "headers"];
                members.into_iter().filter_map(member).collect()
            }
        };
        let status = http_status
            .or_else(|| frame_status(value.get("status")))
            .or_else(|| frame_status(error.get("status")))
            .unwrap_or_else(|| status_for_error_type(error.get("type").and_then(Value::as_str)));
        let class = default_error_type(status);
        for (name, default) in [
            ("type", class),
            ("code", class),
            ("message", "upstream error"),
        ] {
            if !error.get(name).is_some_and(Value::is_string) {
                error.insert(name.to_owned(), default.into());
            }
        }
        if let Some(headers) = headers {
            error.insert("headers".to_owned(), headers.into());
        }
        Self {
            status,
            error: Box::new(error),
        }
    }

    pub(super) fn frame(self) -> Value {
        json!({
            "type": "error",
            "status": self.status,
            "error": *self.error,
        })
    }
}

fn frame_status(status: Option<&Value>) -> Option<u16> {
    status?
        .as_u64()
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
