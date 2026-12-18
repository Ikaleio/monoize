use super::*;

/// Client options are scoped to one native protocol, never a converted attempt.
pub(crate) struct ClientWire {
    provider_type: ProviderType,
    pub(super) codex: bool,
    query: String,
    pub(super) headers: Vec<(axum::http::HeaderName, String)>,
}

impl AppState {
    pub(in crate::handlers) fn with_client_wire(
        mut self,
        provider_type: ProviderType,
        uri: &axum::http::Uri,
        headers: &HeaderMap,
    ) -> Self {
        let query = client_query(uri.query().unwrap_or_default());
        // Codex can use a configured /v1 base as well as its own endpoint.
        // Its private account and turn selectors must not reach Standard.
        let codex = provider_type == ProviderType::Responses
            && (uri.path().contains("/codex/")
                || headers
                    .get("originator")
                    .is_some_and(|v| v.as_bytes().starts_with(b"codex")));
        let headers = headers::client_wire_headers(provider_type, headers);
        self.client_wire = (!query.is_empty() || !headers.is_empty()).then(|| {
            Arc::new(ClientWire {
                provider_type,
                codex,
                query,
                headers,
            })
        });
        self
    }
}

fn query_key(pair: &str) -> Option<std::borrow::Cow<'_, str>> {
    let name = pair.split_once('=').map_or(pair, |(name, _)| name);
    percent_encoding::percent_decode_str(name)
        .decode_utf8()
        .ok()
}

fn client_query(query: &str) -> String {
    // Inspect decoded keys but preserve original escaping, order and repeated values.
    let mut safe = String::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let Some(key) = query_key(pair) else {
            continue;
        };
        let key = key.trim_end_matches("[]");
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            || [
                "key",
                "apikey",
                "api_key",
                "api-key",
                "x-api-key",
                "x-goog-api-key",
                "access_token",
                "access-token",
                "accesstoken",
                "auth_token",
                "auth-token",
                "authtoken",
                "token",
                "auth",
                "authorization",
                "password",
                "client_secret",
                "signature",
                "sig",
                "alt",
            ]
            .iter()
            .any(|reserved| key.eq_ignore_ascii_case(reserved))
        {
            continue;
        }
        if !safe.is_empty() {
            safe.push('&');
        }
        safe.push_str(pair);
    }
    safe
}

impl MonoizeAttempt {
    pub(super) fn client_wire(&self) -> Option<&ClientWire> {
        self.snapshot
            .config
            .client_wire
            .as_deref()
            .filter(|wire| wire.provider_type == self.provider_type)
    }

    /// Keep the configured URL unchanged for credential scope and health checks.
    pub(in crate::handlers) fn upstream_base_url(&self) -> String {
        let Some(wire) = self.client_wire().filter(|wire| !wire.query.is_empty()) else {
            return self.base_url.clone();
        };
        let base = self
            .base_url
            .split_once('#')
            .map_or(self.base_url.as_str(), |(url, _)| url);
        let base = base.strip_suffix('?').unwrap_or(base);
        let configured = base.split_once('?').map(|(_, query)| query);
        let mut url = String::with_capacity(base.len() + wire.query.len() + 1);
        url.push_str(base);
        let mut separator = if configured.is_some() { '&' } else { '?' };
        for pair in wire.query.split('&') {
            if let Some(configured) = configured
                && let Some(key) = query_key(pair)
                && configured
                    .split('&')
                    .filter_map(query_key)
                    .any(|name| name.eq_ignore_ascii_case(&key))
            {
                continue;
            }
            url.push(separator);
            url.push_str(pair);
            separator = '&';
        }
        url
    }
}
