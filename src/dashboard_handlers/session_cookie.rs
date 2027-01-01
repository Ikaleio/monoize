use crate::app::AppState;
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::{HeaderMap, Uri, header, request::Parts};
use monoize_core::client_ip::TrustedProxyConfig;
use reqwest::Url;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// Match the browser's canonical origin to the public authority, including non-default ports.
pub(super) fn request_origin(headers: &HeaderMap, uri: &Uri) -> Option<Url> {
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let raw = origins.next()?.to_str().ok()?;
    let mut hosts = headers.get_all(header::HOST).iter();
    let host = hosts.next().map(|h| h.to_str()).transpose().ok()?;
    let authority = uri.authority().map(|a| a.as_str()).or(host)?;
    if origins.next().is_some()
        || hosts.next().is_some()
        || host.is_some_and(|h| !h.eq_ignore_ascii_case(authority))
    {
        return None;
    }

    let origin = Url::parse(raw).ok()?;
    if !matches!(origin.scheme(), "http" | "https")
        || origin.origin().ascii_serialization() != raw
        || !raw.eq_ignore_ascii_case(&format!("{}://{authority}", origin.scheme()))
    {
        return None;
    }
    Some(origin)
}

/// Cookie attributes shared by dashboard sign-in, registration, rotation and logout.
pub struct SessionCookie {
    secure: bool,
}

impl FromRequestParts<AppState> for SessionCookie {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self::for_request(parts, &state.trusted_proxies))
    }
}

impl SessionCookie {
    fn for_request(parts: &Parts, proxies: &TrustedProxyConfig) -> Self {
        Self {
            secure: !direct_lan_http(parts, proxies),
        }
    }

    pub(super) fn issue(self, token: &str, ttl_days: i64) -> String {
        self.header(token, ttl_days.max(0).saturating_mul(86400))
    }

    pub(super) fn clear(self) -> String {
        self.header("", 0)
    }

    fn header(self, token: &str, max_age: i64) -> String {
        let secure = if self.secure { "; Secure" } else { "" };
        format!(
            "monoize_session={token}; HttpOnly; SameSite=Strict{secure}; Path=/; Max-Age={max_age}"
        )
    }
}

fn direct_lan_http(parts: &Parts, proxies: &TrustedProxyConfig) -> bool {
    // A proxy's connection to Monoize can be plain HTTP even when the browser used TLS.
    // Forwarding headers may only disqualify a request, never authorize plaintext cookies.
    let Some(ConnectInfo(peer)) = parts.extensions.get::<ConnectInfo<SocketAddr>>() else {
        return false;
    };
    let IpAddr::V4(peer_ip) = peer.ip().to_canonical() else {
        return false;
    };
    if !peer_ip.is_private()
        || proxies.contains(peer.ip())
        || parts
            .uri
            .scheme_str()
            .is_some_and(|scheme| scheme != "http")
        || parts.headers.keys().any(|name| {
            matches!(name.as_str(), "forwarded" | "via" | "x-real-ip")
                || name.as_str().starts_with("x-forwarded-")
        })
    {
        return false;
    }
    let Some(origin) = request_origin(&parts.headers, &parts.uri) else {
        return false;
    };
    origin.scheme() == "http"
        && origin.port() != Some(0)
        && origin
            .host_str()
            .and_then(|host| host.parse::<Ipv4Addr>().ok())
            .is_some_and(|ip| ip.is_private())
}
