//! How a connection to an upstream leaves this node.

use serde::{Deserialize, Serialize};
use std::io;
use std::net::{IpAddr, SocketAddr};

/// The only version of IP that may be used. An upstream that checks the source address knows a node
/// by one of its two addresses, so there is no fallback to the other version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IpVersion {
    Ipv4,
    Ipv6,
}

impl IpVersion {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ipv4 => "ipv4",
            Self::Ipv6 => "ipv6",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ipv4" => Some(Self::Ipv4),
            "ipv6" => Some(Self::Ipv6),
            _ => None,
        }
    }

    fn admits(self, ip: IpAddr) -> bool {
        match self {
            Self::Ipv4 => ip.is_ipv4(),
            Self::Ipv6 => ip.is_ipv6(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize)]
pub(crate) struct Egress {
    pub(crate) proxy: Option<String>,
    /// Applies to the names that this node resolves: the upstream, or the proxy in front of it.
    pub(crate) ip: Option<IpVersion>,
}

impl Egress {
    pub(crate) fn new(proxy: Option<&str>, ip: Option<IpVersion>) -> Self {
        let proxy = proxy.map(str::trim).filter(|url| !url.is_empty());
        Self {
            proxy: proxy.map(str::to_owned),
            ip,
        }
    }

    /// Takes the proxy of the node unless there is one already.
    pub(crate) fn or_proxy(mut self, node: Option<&str>) -> Self {
        self.proxy = self.proxy.or_else(|| node.map(str::to_owned));
        self
    }
}

/// The addresses of `host` in the order to try them. An address in place of a name stands for
/// itself, whatever its version.
pub(crate) async fn lookup(
    host: &str,
    port: u16,
    ip: Option<IpVersion>,
) -> io::Result<Vec<SocketAddr>> {
    let host = host.trim_matches(['[', ']']);
    let mut found: Vec<_> = tokio::net::lookup_host((host, port)).await?.collect();
    if let Some(ip) = ip
        && host.parse::<IpAddr>().is_err()
    {
        found.retain(|address| ip.admits(address.ip()));
        if found.is_empty() {
            let message = format!("{host} has no {} address", ip.as_str());
            return Err(io::Error::new(io::ErrorKind::NotFound, message));
        }
    }
    Ok(found)
}

/// Resolves names for HTTP clients as [`lookup`] does.
pub(crate) struct Resolver(pub(crate) Option<IpVersion>);

impl reqwest::dns::Resolve for Resolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let ip = self.0;
        Box::pin(async move {
            let found = lookup(name.as_str(), 0, ip).await?;
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}
