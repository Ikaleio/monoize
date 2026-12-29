use super::*;
use crate::upstream::{
    client_header_parts, compile_passthrough_regex, connection_nominates, has_transport_default,
    is_auth_header, passthrough_pattern,
};
use axum::http::HeaderName;
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::{LazyLock, RwLock};

/// Only explicit Channel rules can use client metadata across protocols.
pub(crate) struct ClientWire {
    provider_type: ProviderType,
    pub(super) codex: bool,
    gemini_v1: bool,
    query: String,
    pub(super) headers: Vec<(HeaderName, String)>,
    pub(super) passthrough_headers: Vec<(HeaderName, String)>,
    pub(super) request_id: Option<String>,
}

fn passthrough_headers(headers: &HeaderMap) -> Vec<(HeaderName, String)> {
    headers
        .keys()
        .filter_map(|name| {
            let key = name.as_str();
            if matches!(
                key,
                "connection"
                    | "keep-alive"
                    | "proxy-connection"
                    | "proxy-authenticate"
                    | "te"
                    | "trailer"
                    | "transfer-encoding"
                    | "upgrade"
                    | "expect"
                    | "cookie"
                    | "host"
                    | "content-length"
                    | "content-type"
                    | "accept-encoding"
                    | "sec-websocket-key"
                    | "sec-websocket-version"
                    | "sec-websocket-extensions"
                    | "sec-websocket-protocol"
                    | "x-request-id"
            ) || is_auth_header(key)
                || key.starts_with("x-monoize-")
                || connection_nominates(headers, key)
            {
                return None;
            }
            let value = headers[name].to_str().ok()?;
            Some((name.clone(), value.to_owned()))
        })
        .collect()
}

impl Gateway {
    pub(in crate::handlers) fn with_client_wire(
        mut self,
        provider_type: ProviderType,
        uri: &axum::http::Uri,
        headers: &HeaderMap,
    ) -> Self {
        self.client_wire = ClientWire::capture(provider_type, uri, headers);
        self
    }
}

impl ClientWire {
    fn capture(
        provider_type: ProviderType,
        uri: &axum::http::Uri,
        headers: &HeaderMap,
    ) -> Option<Arc<Self>> {
        let query = client_query(uri.query().unwrap_or_default());
        // Codex can use a configured /v1 base as well as its own endpoint.
        // Its private account and turn selectors must not reach Standard.
        let codex = provider_type == ProviderType::Responses
            && (uri.path().contains("/codex/")
                || headers
                    .get("originator")
                    .is_some_and(|v| v.as_bytes().starts_with(b"codex")));
        let request_id = headers
            .get("x-request-id")
            .filter(|_| !connection_nominates(headers, "x-request-id"))
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let passthrough_headers = passthrough_headers(headers);
        let headers = headers::client_wire_headers(provider_type, headers);
        (!query.is_empty()
            || !headers.is_empty()
            || !passthrough_headers.is_empty()
            || request_id.is_some())
        .then(|| {
            Arc::new(ClientWire {
                provider_type,
                codex,
                gemini_v1: false,
                query,
                headers,
                passthrough_headers,
                request_id,
            })
        })
    }
}

/// What another Monoize has to know about the client. It travels with the request, because the
/// handshake of a shared socket belongs to no request.
#[derive(serde::Serialize, serde::Deserialize)]
struct Origin {
    protocol: ProviderType,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    headers: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    query: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    codex: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    gemini_v1: bool,
}

impl MonoizeAttempt {
    pub(in crate::handlers) fn source_protocol(
        &self,
        downstream: DownstreamProtocol,
    ) -> DownstreamProtocol {
        if downstream != DownstreamProtocol::Urp {
            return downstream;
        }
        match self.client_wire().map(|w| w.provider_type) {
            Some(ProviderType::Messages) => DownstreamProtocol::AnthropicMessages,
            Some(ProviderType::Responses) => DownstreamProtocol::Responses,
            Some(ProviderType::ChatCompletion) => DownstreamProtocol::ChatCompletions,
            Some(ProviderType::Gemini) => DownstreamProtocol::Gemini,
            Some(ProviderType::OpenaiImage) => DownstreamProtocol::Images,
            _ => downstream,
        }
    }

    /// The [`Origin`] for a request to another Monoize.
    pub(in crate::handlers) fn relayed_origin(
        &self,
        client: DownstreamProtocol,
        gemini_v1: bool,
    ) -> Option<Value> {
        let protocol = match self.source_protocol(client) {
            DownstreamProtocol::Urp => return None,
            DownstreamProtocol::Responses => ProviderType::Responses,
            DownstreamProtocol::AnthropicMessages => ProviderType::Messages,
            DownstreamProtocol::ChatCompletions => ProviderType::ChatCompletion,
            DownstreamProtocol::Gemini => ProviderType::Gemini,
            DownstreamProtocol::Images => ProviderType::OpenaiImage,
        };
        let wire = self
            .client_wire()
            .filter(|wire| wire.provider_type == protocol);
        let mut headers: Vec<_> = wire
            .iter()
            .flat_map(|wire| &wire.headers)
            .filter(|(name, _)| headers::may_forward(name.as_str(), self.forward_client_key))
            .map(|(name, value)| (name.to_string(), value.clone()))
            .collect();
        if protocol == ProviderType::Messages {
            let AnthropicHeaders { version, beta } = &self.client_anthropic_headers;
            if let Some(version) = version {
                headers.push(("anthropic-version".into(), version.clone()));
            }
            if !beta.is_empty() {
                headers.push(("anthropic-beta".into(), beta.join(",")));
            }
        }
        Some(json!(Origin {
            protocol,
            headers,
            query: wire.map(|wire| wire.query.clone()).unwrap_or_default(),
            codex: wire.is_some_and(|wire| wire.codex),
            gemini_v1,
        }))
    }
}

impl Gateway {
    pub(in crate::handlers) fn with_urp_origin(mut self, body: &mut Value) -> AppResult<Self> {
        let Some(raw) = body.as_object_mut().and_then(|body| body.remove("origin")) else {
            return Ok(self);
        };
        let invalid = || {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_urp_origin",
                "invalid URP protocol metadata",
            )
        };
        let origin: Origin = serde_json::from_value(raw).map_err(|_| invalid())?;
        let mut headers = HeaderMap::new();
        for (name, value) in origin.headers {
            headers.append(
                HeaderName::from_bytes(name.as_bytes()).map_err(|_| invalid())?,
                value.parse().map_err(|_| invalid())?,
            );
        }
        // A remote client may only supply the same protocol headers as a local
        // one. Never merge this map into the headers used for authentication.
        let allowed = headers::client_wire_headers(origin.protocol, &headers);
        let mut passthrough = allowed.clone();
        if origin.protocol == ProviderType::Messages {
            for name in ["anthropic-version", "anthropic-beta"] {
                for value in headers.get_all(name) {
                    passthrough.push((
                        HeaderName::from_static(name),
                        value.to_str().map_err(|_| invalid())?.into(),
                    ));
                }
            }
        }
        let query = client_query(&origin.query);
        if query.contains('#') || format!("/?{query}").parse::<axum::http::Uri>().is_err() {
            return Err(invalid());
        }
        self.client_wire = Some(Arc::new(ClientWire {
            provider_type: origin.protocol,
            codex: origin.codex,
            gemini_v1: origin.gemini_v1,
            query,
            headers: allowed,
            passthrough_headers: passthrough,
            request_id: None,
        }));
        Ok(self)
    }
}

impl ClientWire {
    /// Restores what the origin says about the client of the other Monoize.
    pub(in crate::handlers) fn describe(&self, incoming: &mut Incoming) {
        if self.provider_type == ProviderType::Messages {
            let mut headers = HeaderMap::new();
            for (name, value) in &self.passthrough_headers {
                if let Ok(value) = value.parse() {
                    headers.append(name.clone(), value);
                }
            }
            incoming.anthropic = headers::anthropic_client_headers(&headers);
        }
        incoming.gemini_v1 = self.gemini_v1 && self.provider_type == ProviderType::Gemini;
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
        self.snapshot.config.client_wire.as_deref()
    }

    pub(super) fn native_client_wire(&self) -> Option<&ClientWire> {
        self.client_wire()
            .filter(|wire| wire.provider_type == self.provider_type)
    }

    /// Keep the configured URL unchanged for credential scope and health checks.
    pub(in crate::handlers) fn upstream_base_url(&self) -> String {
        let Some(wire) = self
            .native_client_wire()
            .filter(|wire| !wire.query.is_empty())
        else {
            return self.base_url.clone();
        };
        merge_query(&self.base_url, &wire.query)
    }
}

fn merge_query(base: &str, query: &str) -> String {
    let base = base.split_once('#').map_or(base, |(url, _)| url);
    let base = base.strip_suffix('?').unwrap_or(base);
    let configured = base.split_once('?').map(|(_, query)| query);
    let mut url = String::with_capacity(base.len() + query.len() + 1);
    url.push_str(base);
    let mut separator = if configured.is_some() { '&' } else { '?' };
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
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

/// Reuse the Channel's authentication and header policy without forwarding raw credentials.
pub fn model_list_request(
    client: &reqwest::Client,
    channel: &MonoizeChannel,
    key: &str,
    headers: &HeaderMap,
    uri: &axum::http::Uri,
) -> Result<reqwest::RequestBuilder, UpstreamCallError> {
    let protocol = channel.provider_type;
    let path = match protocol {
        ProviderType::Gemini => "/v1beta/models",
        ProviderType::OpenrouterImage => "/v1/images/models",
        _ => "/v1/models",
    };
    let wire = ClientWire::capture(protocol, uri, headers);
    let query = wire.as_ref().map_or("", |w| w.query.as_str());
    let base = merge_query(&channel.base_url, query);
    let provider = build_upstream_provider_config(protocol, "lite", &channel.id, &base);
    let mut extra = Vec::new();
    if protocol == ProviderType::Messages {
        let anthropic = headers::anthropic_client_headers(headers);
        extra.push((
            "anthropic-version".into(),
            anthropic.version.unwrap_or_else(|| "2023-06-01".into()),
        ));
        if !anthropic.beta.is_empty() {
            extra.push(("anthropic-beta".into(), anthropic.beta.join(",")));
        }
    }
    let openai = matches!(
        protocol,
        ProviderType::Responses | ProviderType::ChatCompletion
    );
    for name in [
        "openai-beta",
        "openai-organization",
        "openai-project",
        "if-none-match",
    ] {
        if !openai && name != "if-none-match" {
            continue;
        }
        if let Some(value) = headers.get(name).and_then(|v| v.to_str().ok())
            && !connection_nominates(headers, name)
            && headers::may_forward(name, channel.forward_client_key)
        {
            extra.push((name.into(), value.into()));
        }
    }
    HeaderContext {
        wire: wire.as_deref(),
        forward_client_key: channel.forward_client_key,
        api_key: key,
        upstream_model: "",
        logical_model: "",
    }
    .apply(channel.extra_headers.as_ref(), &mut extra, false);
    let request = client.get(upstream::join_url(&base, path));
    upstream::authorize(request, &provider, key, &extra)
}

fn cached_pattern(pattern: &str) -> Option<Arc<Regex>> {
    static CACHE: LazyLock<RwLock<HashMap<String, Arc<Regex>>>> =
        LazyLock::new(|| RwLock::new(HashMap::new()));
    if let Some(compiled) = CACHE.read().unwrap().get(pattern) {
        return Some(Arc::clone(compiled));
    }
    let compiled = Arc::new(compile_passthrough_regex(pattern).ok()?);
    let mut cache = CACHE.write().unwrap();
    if cache.len() >= 256 && !cache.contains_key(pattern) {
        let victim = cache.keys().next().unwrap().clone();
        cache.remove(&victim);
    }
    cache.insert(pattern.to_owned(), Arc::clone(&compiled));
    Some(compiled)
}

impl ClientWire {
    fn passthrough(
        &self,
        extras: &BTreeMap<String, String>,
        out: &mut Vec<(String, String)>,
        forward_client_key: bool,
    ) {
        if extras.keys().any(|key| key.trim() == "*") {
            self.copy_headers(out, None, forward_client_key);
            return;
        }
        for key in extras.keys() {
            if let Some(pattern) = passthrough_pattern(key.trim()).and_then(cached_pattern) {
                self.copy_headers(out, Some(&pattern), forward_client_key);
            }
        }
    }

    fn copy_headers(
        &self,
        out: &mut Vec<(String, String)>,
        pattern: Option<&Regex>,
        forward_client_key: bool,
    ) {
        // Capture stores one entry per name. Keep native multi-value merges.
        let defaults = out.len();
        for (name, value) in &self.passthrough_headers {
            let name = name.as_str();
            if pattern.is_none_or(|pattern| pattern.is_match(name))
                && !out[..defaults]
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case(name))
                && headers::may_forward(name, forward_client_key)
            {
                out.push((name.to_owned(), value.clone()));
            }
        }
    }
}

pub(super) struct HeaderContext<'a> {
    pub(super) wire: Option<&'a ClientWire>,
    pub(super) forward_client_key: bool,
    pub(super) api_key: &'a str,
    pub(super) upstream_model: &'a str,
    pub(super) logical_model: &'a str,
}

fn per_request(value: &str) -> bool {
    [
        "{client_header:",
        "{model}",
        "{upstream_model}",
        "{logical_model}",
        "{request_id}",
    ]
    .iter()
    .any(|token| value.contains(token))
}

impl HeaderContext<'_> {
    fn append_variables(&self, mut text: &str, out: &mut String) {
        while let Some((literal, rest)) = text.split_once('{') {
            out.push_str(literal);
            let Some((token, tail)) = rest.split_once('}') else {
                out.push('{');
                out.push_str(rest);
                return;
            };
            let replacement = match token {
                "api_key" => self.api_key,
                "model" | "upstream_model" => self.upstream_model,
                "logical_model" => self.logical_model,
                "request_id" => self
                    .wire
                    .and_then(|w| w.request_id.as_deref())
                    .unwrap_or(""),
                _ => {
                    out.push('{');
                    text = rest;
                    continue;
                }
            };
            out.push_str(replacement);
            text = tail;
        }
        out.push_str(text);
    }

    fn expand(&self, mut template: &str) -> Option<String> {
        if !template.contains('{') {
            return Some(template.to_owned());
        }
        let mut out = String::with_capacity(template.len());
        let mut has_client = false;
        while let Some((literal, rest)) = template.split_once("{client_header:") {
            has_client = true;
            self.append_variables(literal, &mut out);
            let (name, fallback, tail) = client_header_parts(rest)?;
            let client_value = self.wire.and_then(|wire| {
                wire.passthrough_headers.iter().find_map(|(key, value)| {
                    key.as_str()
                        .eq_ignore_ascii_case(name)
                        .then_some(value.as_str())
                })
            });
            // Only scan the configured template, never bytes supplied by clients.
            if let Some(value) = client_value.filter(|value| !value.trim().is_empty()) {
                out.push_str(value);
            } else {
                self.append_variables(fallback?, &mut out);
            }
            template = tail;
        }
        self.append_variables(template, &mut out);
        out.retain(|c| !matches!(c, '\r' | '\n'));
        (!has_client || !out.trim().is_empty()).then_some(out)
    }

    pub(super) fn apply(
        &self,
        extra_headers: Option<&BTreeMap<String, String>>,
        out: &mut Vec<(String, String)>,
        static_only: bool,
    ) -> bool {
        let Some(extras) = extra_headers else {
            return false;
        };
        if let Some(wire) = self.wire {
            wire.passthrough(extras, out, self.forward_client_key);
        }
        let mut has_dynamic = false;
        for (name, template) in extras {
            let name = name.trim();
            if name == "*" || passthrough_pattern(name).is_some() {
                has_dynamic |= static_only;
                continue;
            }
            if static_only && per_request(template) {
                has_dynamic = true;
                continue;
            }
            let value = self.expand(template).unwrap_or_default();
            if !value.is_empty()
                && (name.eq_ignore_ascii_case("anthropic-beta")
                    || name.eq_ignore_ascii_case("openai-beta"))
            {
                headers::merge_beta_header(out, name, &value);
                continue;
            }
            out.retain(|(key, _)| !key.eq_ignore_ascii_case(name));
            // Retain an empty marker only when the transport may add a default.
            if !value.is_empty() || has_transport_default(name) {
                out.push((name.to_owned(), value));
            }
        }
        has_dynamic
    }
}

#[cfg(test)]
mod header_resolution_tests {
    use super::*;

    fn wire(headers: &HeaderMap) -> ClientWire {
        ClientWire {
            provider_type: ProviderType::Responses,
            codex: false,
            gemini_v1: false,
            query: String::new(),
            headers: Vec::new(),
            passthrough_headers: passthrough_headers(headers),
            request_id: Some("id-{api_key}".into()),
        }
    }

    fn context(wire: &ClientWire) -> HeaderContext<'_> {
        HeaderContext {
            wire: Some(wire),
            forward_client_key: false,
            api_key: "secret",
            upstream_model: "upstream",
            logical_model: "logical",
        }
    }

    #[test]
    fn client_bytes_are_not_templates_or_header_boundaries() {
        let mut wire = wire(&HeaderMap::new());
        wire.passthrough_headers.push((
            HeaderName::from_static("x-token"),
            "{api_key}\r\n{model}{client_header:other}".into(),
        ));
        let ctx = context(&wire);
        assert_eq!(
            ctx.expand("Bearer {client_header:X-Token|{api_key}}/{request_id}")
                .as_deref(),
            Some("Bearer {api_key}{model}{client_header:other}/id-{api_key}")
        );
        assert_eq!(
            ctx.expand(
                "{client_header:missing|{request_id}}-{{model}}-{upstream_model}-{logical_model}"
            )
            .as_deref(),
            Some("id-{api_key}-{upstream}-upstream-logical")
        );
        assert_eq!(ctx.expand("Bearer {client_header:missing}"), None);
        assert_eq!(ctx.expand("{client_header:missing| }"), None);

        // Missing client_header without fallback suppresses default Authorization and passthrough.
        let rules = BTreeMap::from([
            ("*".into(), String::new()),
            (
                "Authorization".into(),
                "Bearer {client_header:missing}".into(),
            ),
            ("X-Token".into(), "{client_header:missing}".into()),
        ]);
        let mut out = vec![("Authorization".into(), "Bearer secret".into())];
        ctx.apply(Some(&rules), &mut out, false);
        assert_eq!(out, vec![("Authorization".into(), String::new())]);
    }

    #[test]
    fn wildcard_and_regex_cannot_forward_credentials_or_connection_options() {
        let mut incoming = HeaderMap::new();
        for key in [
            "authorization",
            "cookie",
            "proxy-authorization",
            "x-goog-api-key",
            "x-api-key",
            "sec-websocket-key",
            "x-monoize-debug",
            "x-request-id",
            "x-hop",
            "x-safe",
            "other",
        ] {
            incoming.insert(key, "incoming".parse().unwrap());
        }
        incoming.insert("connection", "keep-alive, X-Hop".parse().unwrap());
        let wire = wire(&incoming);
        let ctx = context(&wire);
        assert_eq!(ctx.expand("{client_header:cookie}"), None);
        for rule in ["*", "RE:^X-", "regex:^x-"] {
            let entries = BTreeMap::from([
                (rule.to_owned(), String::new()),
                ("X-Safe".into(), "override".into()),
                ("AnThRoPiC-BeTa".into(), String::new()),
            ]);
            let mut out = vec![("anthropic-beta".into(), "feature".into())];
            ctx.apply(Some(&entries), &mut out, false);
            let mut expected = vec![("X-Safe".to_owned(), "override".to_owned())];
            if rule == "*" {
                expected.insert(0, ("other".into(), "incoming".into()));
            }
            assert_eq!(out, expected);
        }
    }

    #[test]
    fn websocket_probes_resolve_fallbacks_but_prewarm_skips_dynamic_channels() {
        let static_only = BTreeMap::from([("authorization".into(), "Token {api_key}".into())]);
        let (headers, dynamic) =
            headers::resolve_static_ws_extra_headers(Some(&static_only), "secret");
        assert!(!dynamic);
        assert_eq!(
            headers,
            [("authorization".to_owned(), "Token secret".to_owned())]
        );

        let extras = BTreeMap::from([
            (
                "authorization".into(),
                "{client_header:x-token|Token {api_key}}".into(),
            ),
            ("X-Model".into(), "{model}".into()),
            ("X-Req".into(), "{client_header:missing}".into()),
            ("*".into(), "true".into()),
            ("re:^x-".into(), "true".into()),
        ]);
        assert!(headers::resolve_static_ws_extra_headers(Some(&extras), "secret").1);
        let resolved = headers::resolve_probe_ws_headers(
            Some(&extras),
            "secret",
            "physical",
            "logical",
            None,
            false,
        );
        assert_eq!(
            resolved,
            [
                ("X-Model".to_owned(), "physical".to_owned()),
                ("authorization".to_owned(), "Token secret".to_owned()),
            ]
        );
    }
}
