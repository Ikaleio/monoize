//! Outbound anti-SSRF guard (`SsrfPolicy`) and redirect-checked `UntrustedHttpClient`
//! for payload- or script-driven HTTP fetches (media URL resolution and `Monoize.fetch`).

use crate::glob::case_sensitive_glob_match;
use bytes::Bytes;
use ipnet::IpNet;
use reqwest::header::{
    AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, LOCATION, PROXY_AUTHORIZATION,
};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

const MAX_REDIRECTS: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
enum AllowRule {
    Net(IpNet),
    Host { pattern: String, port: Option<u16> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SsrfPolicy {
    enabled: bool,
    rules: Arc<[AllowRule]>,
}

impl Default for SsrfPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            rules: Arc::from([]),
        }
    }
}

impl SsrfPolicy {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            rules: Arc::from([]),
        }
    }

    pub fn compile(enabled: bool, entries: &[String]) -> Result<Self, String> {
        let mut rules = Vec::with_capacity(entries.len());
        for entry in entries {
            rules.push(parse_allow_rule(entry)?);
        }
        Ok(Self {
            enabled,
            rules: Arc::from(rules),
        })
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn matches_ip(&self, ip: IpAddr) -> bool {
        let mapped_v4 = match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4),
            IpAddr::V4(_) => None,
        };
        self.rules.iter().any(|rule| match rule {
            AllowRule::Net(net) => {
                net.contains(&ip) || mapped_v4.is_some_and(|v4| net.contains(&v4))
            }
            AllowRule::Host { .. } => false,
        })
    }

    fn matches_host(&self, host_lower: &str, port: u16) -> bool {
        self.rules.iter().any(|rule| match rule {
            AllowRule::Host {
                pattern,
                port: rule_port,
            } => rule_port.is_none_or(|p| p == port) && host_pattern_matches(pattern, host_lower),
            AllowRule::Net(_) => false,
        })
    }

    fn matches_host_any_port(&self, host_lower: &str) -> bool {
        self.rules.iter().any(|rule| match rule {
            AllowRule::Host { pattern, .. } => host_pattern_matches(pattern, host_lower),
            AllowRule::Net(_) => false,
        })
    }

    pub async fn check_url(&self, url: &reqwest::Url, timeout: Duration) -> Result<(), String> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!("unsupported URL scheme '{}'", url.scheme()));
        }
        let Some(raw_host) = url.host_str() else {
            return Err("URL is missing a host".to_string());
        };
        if !self.enabled {
            return Ok(());
        }
        let port = url
            .port_or_known_default()
            .ok_or_else(|| "URL is missing a known port".to_string())?;
        let host_lower = normalize_host_str(raw_host);
        if self.matches_host(&host_lower, port) {
            return Ok(());
        }
        if let Ok(ip) = host_lower.parse::<IpAddr>() {
            return self.ensure_allowed_ip(ip, &host_lower);
        }
        if host_lower == "localhost" || host_lower.ends_with(".localhost") {
            return Err(format!(
                "blocked by anti-SSRF policy: loopback host '{host_lower}'"
            ));
        }
        let lookup = tokio::time::timeout(
            timeout,
            tokio::net::lookup_host((host_lower.as_str(), port)),
        )
        .await
        .map_err(|_| format!("DNS lookup timed out for '{host_lower}'"))?
        .map_err(|e| format!("DNS lookup failed for '{host_lower}': {e}"))?;
        let mut count = 0usize;
        for addr in lookup {
            count += 1;
            self.ensure_allowed_ip(addr.ip(), &host_lower)?;
        }
        if count == 0 {
            return Err(format!(
                "DNS lookup returned no addresses for '{host_lower}'"
            ));
        }
        Ok(())
    }

    fn ensure_allowed_ip(&self, ip: IpAddr, label: &str) -> Result<(), String> {
        if is_public_ip(ip) || self.matches_ip(ip) {
            Ok(())
        } else {
            Err(format!(
                "blocked by anti-SSRF policy: non-public address {ip} for '{label}'"
            ))
        }
    }
}

fn normalize_host_str(raw: &str) -> String {
    raw.trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

fn host_pattern_matches(pattern: &str, host_lower: &str) -> bool {
    if pattern == "*" || pattern == host_lower {
        return true;
    }
    if let Some(suffix) = pattern.strip_prefix("*.") {
        return host_lower
            .strip_suffix(suffix)
            .is_some_and(|prefix| prefix.ends_with('.'));
    }
    pattern.contains('*') && case_sensitive_glob_match(pattern, host_lower)
}

fn parse_port(raw: &str, entry: &str) -> Result<u16, String> {
    raw.parse::<u16>()
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| format!("invalid port in allowlist entry '{entry}'"))
}

fn parse_allow_rule(entry: &str) -> Result<AllowRule, String> {
    let raw = entry.trim();
    if raw.is_empty() {
        return Err("SSRF allowlist entries must not be empty".to_string());
    }
    if raw.contains("://")
        || raw.contains('?')
        || raw.contains('#')
        || raw.contains('@')
        || raw.chars().any(char::is_whitespace)
    {
        return Err(format!(
            "invalid SSRF allowlist entry '{raw}': expected IP, CIDR, or host[:port]"
        ));
    }
    if raw.contains('/') {
        let net = raw
            .parse::<IpNet>()
            .map_err(|_| format!("invalid CIDR '{raw}' in SSRF allowlist"))?;
        return Ok(AllowRule::Net(net.trunc()));
    }
    if let Ok(ip) = raw.parse::<IpAddr>() {
        return Ok(AllowRule::Net(IpNet::from(ip)));
    }
    if let Some(rest) = raw.strip_prefix('[') {
        let Some((v6_raw, tail)) = rest.split_once(']') else {
            return Err(format!("unclosed '[' in SSRF allowlist entry '{raw}'"));
        };
        let v6 = v6_raw
            .parse::<Ipv6Addr>()
            .map_err(|_| format!("invalid IPv6 address in SSRF allowlist entry '{raw}'"))?;
        if tail.is_empty() {
            return Ok(AllowRule::Net(IpNet::from(IpAddr::V6(v6))));
        }
        let Some(port_raw) = tail.strip_prefix(':') else {
            return Err(format!(
                "invalid port suffix in SSRF allowlist entry '{raw}'"
            ));
        };
        return Ok(AllowRule::Host {
            pattern: v6.to_string(),
            port: Some(parse_port(port_raw, raw)?),
        });
    }
    let (host_part, port) = match raw.rsplit_once(':') {
        Some((h, p)) => (h, Some(parse_port(p, raw)?)),
        None => (raw, None),
    };
    let pattern = host_part.trim_end_matches('.').to_ascii_lowercase();
    if pattern.is_empty()
        || pattern.len() > 253
        || pattern.contains("..")
        || !pattern
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'*'))
    {
        return Err(format!(
            "invalid host pattern in SSRF allowlist entry '{raw}'"
        ));
    }
    Ok(AllowRule::Host { pattern, port })
}

pub(crate) fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    !(o[0] == 0
        || o[0] == 10
        || (o[0] == 100 && (o[1] & 0xc0) == 64)
        || o[0] == 127
        || (o[0] == 169 && o[1] == 254)
        || (o[0] == 172 && (o[1] & 0xf0) == 16)
        || (o[0] == 192 && o[1] == 0 && (o[2] == 0 || o[2] == 2))
        || (o[0] == 192 && o[1] == 88 && o[2] == 99)
        || (o[0] == 192 && o[1] == 168)
        || (o[0] == 198 && ((o[1] & 0xfe) == 18 || (o[1] == 51 && o[2] == 100)))
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 224)
}

fn is_public_ipv6(v6: Ipv6Addr) -> bool {
    if let Some(v4) = v6.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    let s = v6.segments();
    // Global unicast is 2000::/3; exclude Teredo, benchmarking, ORCHID, documentation, and 6to4.
    if (s[0] & 0xe000) != 0x2000 || s[0] == 0x2002 {
        return false;
    }
    if s[0] == 0x2001 {
        return !(s[1] == 0x0000
            || (s[1] == 0x0002 && s[2] == 0x0000)
            || (0x0010..=0x002f).contains(&s[1])
            || s[1] == 0x0db8);
    }
    true
}

/// Dial-time DNS resolver enforcing `SsrfPolicy` to prevent TOCTOU DNS rebinding.
pub(crate) struct GuardedDnsResolver {
    policy: watch::Receiver<Arc<SsrfPolicy>>,
}

impl GuardedDnsResolver {
    pub(crate) fn new(policy: watch::Receiver<Arc<SsrfPolicy>>) -> Self {
        Self { policy }
    }
}

impl reqwest::dns::Resolve for GuardedDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let policy = self.policy.borrow().clone();
        Box::pin(async move {
            let host = normalize_host_str(name.as_str());
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            if policy.enabled && !policy.matches_host_any_port(&host) {
                if host == "localhost" || host.ends_with(".localhost") {
                    return Err(Box::new(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!("blocked by anti-SSRF policy: loopback host '{host}'"),
                    ))
                        as Box<dyn std::error::Error + Send + Sync>);
                }
                for addr in &addrs {
                    if !is_public_ip(addr.ip()) && !policy.matches_ip(addr.ip()) {
                        return Err(Box::new(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            format!(
                                "blocked by anti-SSRF policy: non-public address {} for '{host}'",
                                addr.ip()
                            ),
                        ))
                            as Box<dyn std::error::Error + Send + Sync>);
                    }
                }
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

pub struct OutboundRequest<'a> {
    pub method: reqwest::Method,
    pub url: &'a str,
    pub timeout: Duration,
    pub headers: &'a [(String, String)],
    pub body: Option<Bytes>,
}

/// Outbound HTTP client whose DNS dialer and redirect loop enforce `SsrfPolicy`.
#[derive(Clone)]
pub struct UntrustedHttpClient {
    client: reqwest::Client,
    policy: Arc<SsrfPolicy>,
}

impl UntrustedHttpClient {
    pub(crate) fn new(client: reqwest::Client, policy: Arc<SsrfPolicy>) -> Self {
        Self { client, policy }
    }

    pub fn from_policy(policy: SsrfPolicy) -> Result<Self, String> {
        let policy = Arc::new(policy);
        let rx = watch::channel(Arc::clone(&policy)).1;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .dns_resolver(Arc::new(GuardedDnsResolver::new(rx)))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { client, policy })
    }

    pub async fn get(
        &self,
        url: &str,
        timeout: Duration,
        accept: &str,
    ) -> Result<reqwest::Response, String> {
        let headers = [(
            reqwest::header::ACCEPT.as_str().to_owned(),
            accept.to_owned(),
        )];
        self.send(OutboundRequest {
            method: reqwest::Method::GET,
            url,
            timeout,
            headers: &headers,
            body: None,
        })
        .await
    }

    /// Send sensitive forms to the configured endpoint only, without following redirects.
    pub async fn send_once(
        &self,
        mut request: reqwest::Request,
        timeout: Duration,
    ) -> Result<reqwest::Response, String> {
        self.policy.check_url(request.url(), timeout).await?;
        *request.timeout_mut() = Some(timeout);
        self.client
            .execute(request)
            .await
            .map_err(|error| error.without_url().to_string())
    }

    pub async fn send(&self, req: OutboundRequest<'_>) -> Result<reqwest::Response, String> {
        let mut current =
            reqwest::Url::parse(req.url).map_err(|e| format!("invalid URL '{}': {e}", req.url))?;
        let deadline = tokio::time::Instant::now() + req.timeout;
        let mut method = req.method;
        let mut body = req.body;
        let mut strip_auth = false;
        let mut drop_payload_headers = false;

        for hop in 0..=MAX_REDIRECTS {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(format!("request timed out for {}", req.url));
            }
            self.policy.check_url(&current, remaining).await?;
            let mut builder = self
                .client
                .request(method.clone(), current.clone())
                .timeout(remaining);
            for (name, value) in req.headers {
                if strip_auth && is_sensitive_header(name) {
                    continue;
                }
                if drop_payload_headers && is_payload_header(name) {
                    continue;
                }
                builder = builder.header(name, value);
            }
            if let Some(payload) = &body {
                builder = builder.body(payload.clone());
            }
            let resp = builder
                .send()
                .await
                .map_err(|e| format!("HTTP request failed for {current}: {e}"))?;
            let status = resp.status();
            let Some(loc) = status
                .is_redirection()
                .then(|| resp.headers().get(LOCATION))
                .flatten()
            else {
                return Ok(resp);
            };
            if hop == MAX_REDIRECTS {
                return Err(format!("too many redirects for {}", req.url));
            }
            let loc_str = loc
                .to_str()
                .map_err(|_| format!("invalid redirect Location header from {current}"))?;
            let next = current
                .join(loc_str)
                .map_err(|e| format!("invalid redirect URL '{loc_str}': {e}"))?;
            if !same_origin(&current, &next) {
                strip_auth = true;
            }
            if matches!(status.as_u16(), 301..=303)
                && !matches!(method, reqwest::Method::GET | reqwest::Method::HEAD)
            {
                method = reqwest::Method::GET;
                body = None;
                drop_payload_headers = true;
            }
            current = next;
        }
        Err(format!("too many redirects for {}", req.url))
    }
}

fn same_origin(a: &reqwest::Url, b: &reqwest::Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

fn is_sensitive_header(name: &str) -> bool {
    name.eq_ignore_ascii_case(AUTHORIZATION.as_str())
        || name.eq_ignore_ascii_case(COOKIE.as_str())
        || name.eq_ignore_ascii_case(PROXY_AUTHORIZATION.as_str())
}

fn is_payload_header(name: &str) -> bool {
    name.eq_ignore_ascii_case(CONTENT_TYPE.as_str())
        || name.eq_ignore_ascii_case(CONTENT_LENGTH.as_str())
}

#[cfg(test)]
#[path = "ssrf_tests.rs"]
mod tests;
