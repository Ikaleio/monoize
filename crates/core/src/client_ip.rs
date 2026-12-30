use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use ipnet::IpNet;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

pub(crate) const CANONICAL_CLIENT_IP_HEADER: HeaderName =
    HeaderName::from_static("x-monoize-client-ip");

#[derive(Clone, Debug, Default)]
pub struct TrustedProxyConfig {
    networks: Arc<Vec<IpNet>>,
}

impl TrustedProxyConfig {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let networks = raw
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(|entry| {
                entry
                    .parse::<IpNet>()
                    .map_err(|error| format!("invalid trusted proxy CIDR {entry:?}: {error}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            networks: Arc::new(networks),
        })
    }

    pub fn contains(&self, address: IpAddr) -> bool {
        let canonical = address.to_canonical();
        self.networks
            .iter()
            .any(|network| network.contains(&address) || network.contains(&canonical))
    }
}

pub(crate) async fn canonical_client_ip_middleware(
    State(trusted_proxies): State<TrustedProxyConfig>,
    mut request: Request,
    next: Next,
) -> Response {
    request.headers_mut().remove(&CANONICAL_CLIENT_IP_HEADER);

    if let Some(peer) = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|connect| connect.0.ip())
    {
        let canonical = canonical_client_ip(peer, request.headers(), &trusted_proxies);
        if let Ok(value) = HeaderValue::from_str(&canonical.to_string()) {
            request
                .headers_mut()
                .insert(CANONICAL_CLIENT_IP_HEADER.clone(), value);
        }
    }

    next.run(request).await
}

pub fn canonical_client_ip_from_headers(headers: &HeaderMap) -> Option<IpAddr> {
    headers
        .get(&CANONICAL_CLIENT_IP_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
}

fn canonical_client_ip(
    peer: IpAddr,
    headers: &HeaderMap,
    trusted_proxies: &TrustedProxyConfig,
) -> IpAddr {
    let peer = peer.to_canonical();
    if !trusted_proxies.contains(peer) {
        return peer;
    }
    // `Forwarded` is not read at all: Caddy and Nginx pass on the one that the client made up.
    let header = if headers.contains_key("x-forwarded-for") {
        "x-forwarded-for"
    } else {
        "x-real-ip"
    };
    // Every proxy adds the address it saw at the right end, some of them as another header line.
    // What stands left of the first untrusted address is only a claim of that client.
    headers
        .get_all(header)
        .iter()
        .rev()
        .flat_map(|line| line.to_str().unwrap_or_default().rsplit(','))
        .map_while(|address| {
            address
                .trim()
                .parse::<IpAddr>()
                .ok()
                .map(|ip| ip.to_canonical())
        })
        .find(|address| !trusted_proxies.contains(*address))
        .unwrap_or(peer)
}
