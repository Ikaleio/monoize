pub(crate) mod keys;
use super::config::expand_env;
use keys::{KeyConfig, Keys};
use monoize_core::auth::AuthResult;
use monoize_core::error::{AppError, AppResult};
use monoize_core::handlers::gemini::{QueryKey, strip_query_key};
use monoize_core::monoize_routing::{MonoizeProvider, ResponsesWsMode};
use std::sync::Arc;

use axum::Json;
use axum::extract::{OriginalUri, Request};
use axum::http::{
    HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header, header::AUTHORIZATION,
};
use axum::response::{IntoResponse, Response};
use percent_encoding::percent_decode_str;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::net::IpAddr;

// Upgraded sockets reauthenticate from their headers every turn, even after
// configuration reloads. Carry only a lookup digest, never an upstream token.
const PATH_KEY: &str = "x-monoize-path-key";

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct LiteInboundConfig {
    pub allow_public_no_auth: bool,
    path_prefix: Option<String>,
    stealth: Option<bool>,
    reasoning_envelope: Option<bool>,
    responses_ws_mode: ResponsesWsMode,
    api_keys: Vec<String>,
    keys: Vec<KeyConfig>,
    require_key: Option<bool>,
    gate: Option<LiteGateConfig>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LiteGateConfig {
    header: Option<String>,
    tokens: Vec<String>,
    allow_key_prefix: Option<bool>,
}

struct Gate {
    header: HeaderName,
    tokens: Vec<[u8; 32]>,
    allow_key_prefix: bool,
}

pub struct CompiledLiteInbound {
    pub(super) stealth: bool,
    pub(super) secrets: Vec<String>,
    pub(super) client_key: Result<Option<String>, String>,
    path_prefix: Option<String>,
    gate: Option<Gate>,
    pub(crate) keys: Arc<Keys>,
    local: AuthResult,
    forward_client_key: bool,
    require_client_key: bool,
}

impl LiteInboundConfig {
    pub fn compile(
        mut self,
        bind: IpAddr,
        providers: &[MonoizeProvider],
    ) -> Result<CompiledLiteInbound, String> {
        let mut forward_client_key = false;
        let mut has_fixed_channel = false;
        for channel in providers
            .iter()
            .flat_map(|p| &p.channels)
            .filter(|c| c.weight > 0)
        {
            forward_client_key |= channel.forward_client_key;
            has_fixed_channel |= !channel.forward_client_key;
        }
        if !providers.is_empty() && !forward_client_key && !has_fixed_channel {
            return Err("at least one channel must have positive weight".into());
        }
        let has_keys = !self.api_keys.is_empty() || !self.keys.is_empty();
        if self.require_key == Some(false) && !bind.is_loopback() && has_keys {
            return Err("inbound.require_key may only be disabled on a loopback listener".into());
        }
        if forward_client_key && (has_keys || self.require_key == Some(true)) {
            return Err(
                "forward_client_key upstreams cannot be combined with inbound.api_keys or inbound.keys; use [inbound.gate] instead"
                    .into(),
            );
        }
        if self.gate.is_none()
            && !has_keys
            && self.require_key != Some(true)
            && has_fixed_channel
            && !bind.is_loopback()
            && !self.allow_public_no_auth
        {
            return Err(
                "public Lite listener requires inbound authentication or --allow-public-no-auth"
                    .into(),
            );
        }
        let mut secrets = Vec::new();
        let gate = self
            .gate
            .take()
            .map(|g| g.compile(&mut secrets))
            .transpose()?;
        let first_key = secrets.len();
        let path_prefix = self.path_prefix.take().map(normalize_prefix).transpose()?;
        let stealth = self
            .stealth
            .unwrap_or(gate.is_some() || path_prefix.is_some());
        let reasoning = self.reasoning_envelope.unwrap_or(true);
        let local = KeyConfig::default().compile(None, reasoning, self.responses_ws_mode)?;
        let keys = Arc::new(Keys::compile(self, &mut secrets)?);
        let first = secrets.get(first_key);
        let client_key = match &gate {
            _ if !has_fixed_channel => Err("This upstream requires the client's own API key. Configure a fixed upstream key first.".into()),
            _ if keys.required() && first.is_none() => Err("Create an API key before connecting a client.".into()),
            Some(g) if !g.allow_key_prefix => Err("The gateway requires a separate authentication header. Enable inbound.gate.allow_key_prefix to connect a client.".into()),
            Some(_) => Ok(Some(format!("{}:{}", secrets[0], first.map_or("monoize", String::as_str)))),
            None => Ok(first.cloned()),
        };
        Ok(CompiledLiteInbound {
            secrets,
            client_key,
            stealth,
            path_prefix,
            gate,
            keys,
            local,
            forward_client_key,
            require_client_key: !has_fixed_channel,
        })
    }
}

fn normalize_prefix(raw: String) -> Result<String, String> {
    let raw = expand_env(raw)?;
    let path = raw.trim().trim_matches('/');
    let prefix = format!("/{path}");
    if path.is_empty() || path.contains(['?', '#']) || prefix.parse::<Uri>().is_err() {
        return Err("inbound.path_prefix must be a non-empty URL path".into());
    }
    Ok(prefix)
}

fn strip_prefix(request: &mut Request, prefix: &str) -> bool {
    let uri = request.uri();
    let Some(path) = uri.path().strip_prefix(prefix) else {
        return false;
    };
    if !path.is_empty() && !path.starts_with('/') {
        return false;
    }
    let mut target = if path.is_empty() {
        "/".to_owned()
    } else {
        path.to_owned()
    };
    if let Some(query) = uri.query() {
        target.push('?');
        target.push_str(query);
    }
    let mut parts = uri.clone().into_parts();
    parts.path_and_query = Some(
        target
            .parse()
            .expect("stripping a path segment preserves the URI"),
    );
    let uri = Uri::from_parts(parts).expect("only the URI path changed");
    if let Some(original) = request.extensions_mut().get_mut::<OriginalUri>() {
        original.0 = uri.clone();
    }
    *request.uri_mut() = uri;
    // The outer query sanitizer could not recognize Gemini behind the prefix.
    strip_query_key(request);
    true
}

impl LiteGateConfig {
    fn compile(self, secrets: &mut Vec<String>) -> Result<Gate, String> {
        let header = self
            .header
            .as_deref()
            .unwrap_or("x-monoize-auth")
            .parse()
            .map_err(|_| "invalid inbound.gate.header")?;
        let allow_key_prefix = self.allow_key_prefix.unwrap_or(true);
        let raw_tokens = self
            .tokens
            .into_iter()
            .map(expand_env)
            .collect::<Result<Vec<_>, _>>()?;
        if raw_tokens.is_empty() || raw_tokens.iter().any(|token| token.trim().is_empty()) {
            return Err(
                "inbound.gate.tokens requires at least one token and no empty entries".into(),
            );
        }
        if allow_key_prefix && raw_tokens.iter().any(|token| token.contains(':')) {
            return Err(
                "inbound.gate.tokens entries must not contain ':' when allow_key_prefix is enabled"
                    .into(),
            );
        }
        let tokens = raw_tokens
            .iter()
            .map(|token| gate_digest(token.as_bytes()))
            .collect();
        secrets.extend(raw_tokens);
        Ok(Gate {
            header,
            tokens,
            allow_key_prefix,
        })
    }
}

#[allow(
    deprecated,
    reason = "ring exposes its constant-time byte comparison through this API"
)]
fn matches_secret(actual: &[u8], expected: &[u8]) -> bool {
    ring::constant_time::verify_slices_are_equal(actual, expected).is_ok()
}

fn gate_digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"monoize-lite-gate:")
        .chain_update(bytes)
        .finalize()
        .into()
}

fn key_digest(key: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"monoize-lite-key:")
        .chain_update(key)
        .finalize()
        .into()
}

fn digest(domain: &str, key: &str) -> String {
    hex::encode(
        Sha256::new()
            .chain_update(domain)
            .chain_update(key)
            .finalize(),
    )
}

fn bearer(value: &str) -> Option<&str> {
    let (scheme, key) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("Bearer").then(|| key.trim())
}

impl Gate {
    fn matches(&self, actual: &[u8]) -> bool {
        let actual_digest = gate_digest(actual);
        let mut matched = false;
        for expected in &self.tokens {
            matched |= matches_secret(&actual_digest, expected);
        }
        matched
    }

    fn remove_prefix<'a>(&self, key: &'a str) -> Option<&'a str> {
        let (token, raw) = key.split_once(':')?;
        let trimmed = raw.trim();
        (self.matches(token.as_bytes()) && !trimmed.is_empty()).then_some(trimmed)
    }

    fn strip_header(&self, value: &mut HeaderValue, authorization: bool) -> bool {
        let Ok(text) = value.to_str() else {
            return false;
        };
        let key = if authorization {
            bearer(text)
        } else {
            Some(text)
        };
        let Some(raw) = key.and_then(|key| self.remove_prefix(key)) else {
            return false;
        };
        let mut stripped = if authorization {
            HeaderValue::from_str(&format!("Bearer {raw}"))
        } else {
            HeaderValue::from_str(raw)
        }
        .expect("stripping an ASCII prefix leaves a valid header value");
        stripped.set_sensitive(true);
        *value = stripped;
        true
    }

    fn strip_credentials(&self, request: &mut Request) -> bool {
        let mut accepted = false;
        for name in ["authorization", "x-api-key", "x-goog-api-key"] {
            if let Some(value) = request.headers_mut().get_mut(name) {
                accepted |= self.strip_header(value, name == "authorization");
            }
        }
        if let Some(QueryKey(key)) = request.extensions_mut().get_mut::<QueryKey>()
            && let Some(raw) = self.remove_prefix(key)
        {
            *key = raw.to_owned();
            accepted = true;
        }
        accepted
    }
}

fn ip_literal(host: &str) -> Option<IpAddr> {
    host.strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host)
        .parse()
        .ok()
}

fn localhost(host: &str) -> bool {
    let name = host.strip_suffix('.').unwrap_or(host);
    name.rsplit('.')
        .next()
        .is_some_and(|label| label.eq_ignore_ascii_case("localhost"))
}

fn allowed_host(host: &str) -> bool {
    localhost(host) || ip_literal(host).is_some()
}

fn browser_allowed(request: &Request) -> bool {
    // HTTP/2 carries :authority instead of Host. Check both when both were supplied.
    if request.uri().host().is_some_and(|host| !allowed_host(host)) {
        return false;
    }
    for host in request.headers().get_all(header::HOST) {
        let Ok(host) = host.to_str() else {
            return false;
        };
        let Ok(authority) = host.parse::<axum::http::uri::Authority>() else {
            return false;
        };
        if host.contains('@') || !allowed_host(authority.host()) {
            return false;
        }
    }
    for origin in request.headers().get_all(header::ORIGIN) {
        let Some(url) = origin
            .to_str()
            .ok()
            .and_then(|s| reqwest::Url::parse(s).ok())
        else {
            // Opaque origins such as sandboxed pages send the literal `null`.
            return false;
        };
        if matches!(url.scheme(), "http" | "https")
            && !url.host_str().is_some_and(|host| {
                localhost(host) || ip_literal(host).is_some_and(|ip| ip.is_loopback())
            })
        {
            return false;
        }
    }
    true
}

fn caller_key<'a>(
    headers: &'a HeaderMap,
    gemini_key: Option<&'a str>,
) -> AppResult<Option<&'a str>> {
    if let Some(value) = headers.get(AUTHORIZATION) {
        return value
            .to_str()
            .ok()
            .and_then(bearer)
            .filter(|key| !key.is_empty())
            .map(Some)
            .ok_or_else(|| {
                AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", "invalid auth")
            });
    }
    Ok(["x-api-key", "x-goog-api-key"]
        .into_iter()
        .filter_map(|name| headers.get(name)?.to_str().ok())
        .chain(gemini_key)
        .map(str::trim)
        .find(|key| !key.is_empty()))
}

impl CompiledLiteInbound {
    fn path_key(&self, request: &mut Request, gate_open: bool) -> bool {
        let uri = request.uri().clone();
        let raw = uri.path()["/c/".len()..].split('/').next().unwrap();
        let Ok(key) = percent_decode_str(raw).decode_utf8() else {
            return false;
        };
        let key = if let Some(gate) = &self.gate {
            let prefixed = gate
                .allow_key_prefix
                .then(|| gate.remove_prefix(&key))
                .flatten();
            match prefixed {
                Some(key) => key,
                None if gate_open => key.as_ref(),
                None => return false,
            }
        } else {
            key.as_ref()
        };
        let digest = key_digest(key);
        let Some(&index) = self.keys.lookup.get(&digest) else {
            return false;
        };
        if !self.keys.rows[index].active() {
            return false;
        }
        let prefix = &uri.path()[.."/c/".len() + raw.len()];
        strip_prefix(request, prefix);
        request.extensions_mut().remove::<QueryKey>();
        let headers = request.headers_mut();
        for name in [
            "authorization",
            "x-api-key",
            "x-goog-api-key",
            "api-key",
            "proxy-authorization",
        ] {
            headers.remove(name);
        }
        let mut value = HeaderValue::from_str(&hex::encode(digest)).expect("hex digest");
        value.set_sensitive(true);
        headers.insert(PATH_KEY, value);
        true
    }

    pub(super) fn client_auth(&self) -> &AuthResult {
        self.keys.rows.first().map_or(&self.local, |k| &k.auth)
    }

    pub fn path_prefix(&self) -> Option<&str> {
        self.path_prefix.as_deref()
    }

    pub fn security_badges(&self) -> Vec<String> {
        let mut badges = Vec::new();
        if let Some(gate) = &self.gate {
            let mode = if gate.allow_key_prefix {
                format!("gate:{}+prefix", gate.header)
            } else {
                format!("gate:{}", gate.header)
            };
            badges.push(mode);
        }
        if !self.keys.rows.is_empty() || self.keys.required() {
            badges.push(format!("keys:{}", self.keys.rows.len()));
        } else if self.forward_client_key {
            badges.push(String::from("passthrough"));
        } else if self.gate.is_none() {
            badges.push(String::from("local-open"));
        }
        if self.stealth {
            badges.push(String::from("stealth:404"));
        }
        badges
    }

    pub(super) fn check_ingress(&self, request: &mut Request) -> Result<(), Box<Response>> {
        if self.gate.is_none() && !self.keys.required() && !browser_allowed(request) {
            let status = if self.stealth {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::FORBIDDEN
            };
            return Err(Box::new(status.into_response()));
        }
        let header = self
            .gate
            .as_ref()
            .and_then(|gate| request.headers_mut().remove(&gate.header));
        // No external request may supply the internal lookup header.
        request.headers_mut().remove(PATH_KEY);
        let prefix = self
            .path_prefix
            .as_deref()
            .filter(|p| !strip_prefix(request, p));
        let path_key = request.uri().path().starts_with("/c/");
        let authorized = self
            .gate
            .as_ref()
            .zip(header)
            .is_some_and(|(gate, value)| gate.matches(value.as_bytes()));
        let accepted = if path_key {
            self.path_key(request, authorized)
        } else if let Some(gate) = &self.gate {
            // Strip prefixed credentials even when a dedicated header already authenticated the gate.
            (gate.allow_key_prefix && gate.strip_credentials(request)) || authorized
        } else {
            true
        };
        if prefix.is_some_and(|p| !path_key || !accepted || !strip_prefix(request, p)) {
            return Err(Box::new(if self.stealth {
                StatusCode::NOT_FOUND.into_response()
            } else {
                (
                    StatusCode::NOT_FOUND,
                    Json(serde_json::json!({"error":{"code":"not_found","message":"not found"}})),
                )
                    .into_response()
            }));
        }
        if accepted {
            return Ok(());
        }
        Err(Box::new(if self.stealth {
            StatusCode::NOT_FOUND.into_response()
        } else {
            let body =
                serde_json::json!({"error":{"code":"unauthorized","message":"unauthorized"}});
            (StatusCode::UNAUTHORIZED, Json(body)).into_response()
        }))
    }

    pub(super) fn authenticate(
        &self,
        headers: &HeaderMap,
        gemini_key: Option<&str>,
    ) -> AppResult<AuthResult> {
        let unauthorized =
            |message| AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", message);
        let authenticate_key = |digest| {
            self.keys
                .lookup
                .get(&digest)
                .and_then(|&i| self.keys.rows[i].authenticate())
                .ok_or_else(|| unauthorized("invalid token"))
        };
        if let Some(value) = headers.get(PATH_KEY) {
            let mut digest = [0; 32];
            hex::decode_to_slice(value.as_bytes(), &mut digest).expect("internal lookup digest");
            return authenticate_key(digest);
        }
        let key = caller_key(headers, gemini_key)?;
        if let Some(raw) = key {
            // Open gateways without keys accept dummy tokens required by some SDKs.
            if !self.keys.rows.is_empty() || self.keys.required() {
                return authenticate_key(key_digest(raw));
            }
        } else if self.keys.required() {
            return Err(unauthorized("missing auth"));
        } else if self.require_client_key {
            return Err(AppError::new(
                StatusCode::UNAUTHORIZED,
                "missing_upstream_api_key",
                "missing upstream API key",
            ));
        }
        let mut auth = self.local.clone();
        if self.forward_client_key
            && let Some(raw) = key
        {
            let id = digest("monoize-lite-pt:", raw);
            auth.tenant_id = format!("lite:pt:{id}");
            auth.api_key_id = Some(format!("pt:{id}"));
            auth.passthrough_api_key = Some(raw.to_owned());
        }
        Ok(auth)
    }
}
