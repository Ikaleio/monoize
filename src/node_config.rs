use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use dashmap::DashMap;
use percent_encoding::percent_decode_str;

type ProxyCredentials<'a> = (Cow<'a, str>, Cow<'a, str>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeRole {
    Primary,
    Replica,
}

impl NodeRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            NodeRole::Primary => "primary",
            NodeRole::Replica => "replica",
        }
    }
}

#[derive(Debug, Clone)]
pub struct NodeSettings {
    pub role: NodeRole,
    pub replica_primary_url: Option<String>,
    pub replica_token: Option<String>,
    /// Optional fixed replica identity (`MONOIZE_REPLICA_ID`); validated per M9 on replicas.
    pub replica_id: Option<String>,
    pub upstream_proxy_url: Option<String>,
    pub config_poll_interval: Duration,
    pub metering_ship_interval: Duration,
    pub metering_ship_batch_max_entries: usize,
    pub metering_spool_dir: PathBuf,
    pub metering_spool_max_bytes: u64,
}

impl NodeSettings {
    pub fn primary_default() -> Self {
        crate::runtime_settings::Options::default()
            .node()
            .expect("valid default node")
    }

    /// Cross-field validation per PRP3–PRP5 and PX2. `database_dsn` participates in the
    /// replica-requires-PostgreSQL rule because backend selection is DSN-driven (DB4).
    pub fn validate(&self) -> Result<(), (&'static str, String)> {
        if let Some(proxy_url) = &self.upstream_proxy_url {
            validate_http_proxy_url(proxy_url).map_err(|detail| {
                (
                    "upstream_proxy_config_invalid",
                    format!("`MONOIZE_UPSTREAM_PROXY_URL` {detail}"),
                )
            })?;
        }
        if let Some(id) = &self.replica_id
            && crate::replica::metering::parse_uuid_v4(id).is_none()
        {
            return Err(("replica_id_invalid", "replica_id must be a UUID v4".into()));
        }
        Ok(())
    }

    pub fn validate_for_dsn(&self, database_dsn: &str) -> Result<(), (&'static str, String)> {
        self.validate()?;
        if self
            .replica_token
            .as_deref()
            .is_some_and(|token| !token.is_empty() && token.chars().count() < 32)
        {
            return Err((
                "replica_token_too_short",
                "`MONOIZE_REPLICA_TOKEN` must contain at least 32 characters".to_string(),
            ));
        }
        if self.role == NodeRole::Replica {
            let lowered = database_dsn.to_ascii_lowercase();
            if lowered.starts_with("sqlite://")
                || lowered.starts_with("sqlite:")
                || lowered.contains(":memory:")
            {
                return Err((
                    "replica_requires_postgres",
                    "a replica node requires a PostgreSQL DSN; SQLite is not supported for replicas".to_string(),
                ));
            }
            let url_ok = self
                .replica_primary_url
                .as_deref()
                .and_then(|raw| reqwest::Url::parse(raw).ok())
                .is_some_and(|url| matches!(url.scheme(), "http" | "https"));
            if !url_ok {
                return Err((
                    "replica_primary_url_required",
                    "`MONOIZE_PRIMARY_INTERNAL_URL` must be set to an absolute http(s) URL on a replica"
                        .to_string(),
                ));
            }
            if self.replica_token.as_deref().unwrap_or("").is_empty() {
                return Err((
                    "replica_token_required",
                    "`MONOIZE_REPLICA_TOKEN` must be set to a non-empty value on a replica"
                        .to_string(),
                ));
            }
        }
        Ok(())
    }

    pub fn is_replica(&self) -> bool {
        self.role == NodeRole::Replica
    }
}

fn validate_http_proxy_url(raw: &str) -> Result<(), String> {
    let url = parse_proxy_url(raw)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("must use scheme http or https".into());
    }
    Ok(())
}

fn parse_proxy_url(raw: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(raw).map_err(|error| format!("is not a valid URL: {error}"))?;
    if url.host_str().is_none() {
        return Err("must contain a host".into());
    }
    Ok(url)
}

pub(crate) fn parse_channel_proxy_url(raw: &str) -> Result<reqwest::Url, String> {
    let mut url = parse_proxy_url(raw)?;
    let credentials = proxy_credentials(&url)?;
    match url.scheme() {
        "http" | "https" => {}
        "socks5" | "socks5h" => {
            if let Some((username, password)) = credentials
                && (!(1..=255).contains(&username.len()) || !(1..=255).contains(&password.len()))
            {
                return Err("SOCKS5 username and password must each contain 1–255 bytes".into());
            }
            if url.port().is_none() {
                url.set_port(Some(1080))
                    .map_err(|()| "cannot set the SOCKS5 proxy port")?;
            }
        }
        _ => return Err("must use scheme http, https, socks5, or socks5h".into()),
    }
    // Reqwest's proxy matcher requires an HTTP URI and skips URLs it cannot parse.
    url.as_str()
        .parse::<axum::http::Uri>()
        .map_err(|_| "is not a valid proxy URI")?;
    Ok(url)
}

pub(crate) fn proxy_credentials(
    url: &reqwest::Url,
) -> Result<Option<ProxyCredentials<'_>>, String> {
    let username = url.username();
    let password = url.password();
    if username.is_empty() && password.is_none() {
        return Ok(None);
    }
    let username = percent_decode_str(username)
        .decode_utf8()
        .map_err(|_| "proxy username must decode to UTF-8")?;
    let password = percent_decode_str(password.unwrap_or_default())
        .decode_utf8()
        .map_err(|_| "proxy password must decode to UTF-8")?;
    Ok(Some((username, password)))
}

struct SocksDnsResolver;

impl reqwest::dns::Resolve for SocksDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            // Reqwest passes bracketed IPv6 literals to the resolver for socks5.
            let host = name.as_str().trim_matches(['[', ']']);
            let addresses = tokio::net::lookup_host((host.to_owned(), 0)).await?;
            Ok(Box::new(addresses) as reqwest::dns::Addrs)
        })
    }
}

fn build_client(
    proxy: Option<reqwest::Proxy>,
    resolve_socks_locally: bool,
) -> Result<reqwest::Client, String> {
    client_builder(proxy, resolve_socks_locally)
        .build()
        .map_err(|error| error.to_string())
}

fn client_builder(
    proxy: Option<reqwest::Proxy>,
    resolve_socks_locally: bool,
) -> reqwest::ClientBuilder {
    let mut builder = reqwest::Client::builder()
        .user_agent("monoize/0.1")
        .tcp_nodelay(true)
        // Hyper starts adaptive H2 windows at 65,535 bytes and grows with BDP.
        // Reqwest 0.13 does not expose Hyper's HTTP/1 read buffer setting.
        .http2_adaptive_window(true)
        .http2_keep_alive_interval(Some(Duration::from_secs(30)))
        .http2_keep_alive_timeout(Duration::from_secs(10))
        .http2_keep_alive_while_idle(false)
        .pool_max_idle_per_host(256)
        .pool_idle_timeout(Duration::from_secs(90))
        // PX4: internal callers rely on this builder bypassing environment-inherited proxies;
        // external callers get exactly one explicit proxy from configuration below.
        .no_proxy();
    if let Some(proxy) = proxy {
        builder = builder.proxy(proxy);
    }
    if resolve_socks_locally {
        builder = builder.dns_resolver(std::sync::Arc::new(SocksDnsResolver));
    }
    builder
}

/// A discovery redirect must never carry a caller's API key to a second origin.
pub(crate) fn discovery_client(proxy_url: Option<&str>) -> Result<reqwest::Client, String> {
    let url = proxy_url.map(parse_channel_proxy_url).transpose()?;
    let local_dns = url.as_ref().is_some_and(|url| url.scheme() == "socks5");
    let proxy = url
        .map(reqwest::Proxy::all)
        .transpose()
        .map_err(|_| "cannot configure the discovery proxy")?;
    client_builder(proxy, local_dns)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| error.to_string())
}

struct ProxyClient {
    client: reqwest::Client,
    last_used_secs: AtomicU64,
}

fn proxy_clock_secs() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_secs()
}

struct GlobalClient {
    client: reqwest::Client,
    proxy_url: Option<String>,
}

impl GlobalClient {
    fn new(url: Option<&str>) -> Result<Self, String> {
        let proxy = url
            .map(reqwest::Proxy::all)
            .transpose()
            .map_err(|_| "cannot configure the node proxy")?;
        Ok(Self {
            client: build_client(proxy, false)?,
            proxy_url: url.map(str::to_owned),
        })
    }
}

fn build_untrusted_client(
    url: Option<&str>,
    ssrf_rx: tokio::sync::watch::Receiver<std::sync::Arc<crate::ssrf::SsrfPolicy>>,
) -> Result<reqwest::Client, String> {
    let proxy = url
        .map(reqwest::Proxy::all)
        .transpose()
        .map_err(|_| "cannot configure the node proxy")?;
    let mut builder = reqwest::Client::builder()
        .user_agent("monoize/0.1")
        .tcp_nodelay(true)
        .http2_adaptive_window(true)
        .http2_keep_alive_interval(Some(Duration::from_secs(30)))
        .http2_keep_alive_timeout(Duration::from_secs(10))
        .http2_keep_alive_while_idle(false)
        .pool_max_idle_per_host(64)
        .pool_idle_timeout(Duration::from_secs(60))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(std::sync::Arc::new(crate::ssrf::GuardedDnsResolver::new(
            ssrf_rx,
        )));
    if let Some(proxy) = proxy {
        builder = builder.proxy(proxy);
    }
    builder.build().map_err(|error| error.to_string())
}

/// Per-process HTTP client registry implementing PX3/PX6/PX7:
/// one global client honoring `MONOIZE_UPSTREAM_PROXY_URL`, one no-proxy internal client,
/// one anti-SSRF guarded untrusted client, and a cache of clients keyed by custom channel proxy URL.
#[derive(Clone)]
pub struct HttpClients {
    global: tokio::sync::watch::Sender<GlobalClient>,
    untrusted: tokio::sync::watch::Sender<reqwest::Client>,
    ssrf_policy: tokio::sync::watch::Sender<std::sync::Arc<crate::ssrf::SsrfPolicy>>,
    internal: std::sync::Arc<reqwest::Client>,
    per_proxy: std::sync::Arc<DashMap<String, ProxyClient>>,
}

impl HttpClients {
    pub fn new(upstream_proxy_url: Option<&str>) -> Result<Self, String> {
        let global = tokio::sync::watch::channel(GlobalClient::new(upstream_proxy_url)?).0;
        let default_ssrf = std::sync::Arc::new(crate::ssrf::SsrfPolicy::default());
        let (ssrf_policy, ssrf_rx) = tokio::sync::watch::channel(default_ssrf);
        let untrusted =
            tokio::sync::watch::channel(build_untrusted_client(upstream_proxy_url, ssrf_rx)?).0;
        let internal = std::sync::Arc::new(build_client(None, false)?);
        Ok(Self {
            global,
            untrusted,
            ssrf_policy,
            internal,
            per_proxy: std::sync::Arc::new(DashMap::new()),
        })
    }

    /// Client for calls that are part of Monoize's own cluster protocol (PX4/PX8).
    pub fn internal(&self) -> reqwest::Client {
        self.internal.as_ref().clone()
    }

    /// The node-global external client (PX3), used when a channel follows global.
    pub fn global_client(&self) -> reqwest::Client {
        self.global.borrow().client.clone()
    }

    /// Guarded client for payload- or script-driven outbound URLs (media URLs, `Monoize.fetch`).
    pub fn untrusted_client(&self) -> crate::ssrf::UntrustedHttpClient {
        crate::ssrf::UntrustedHttpClient::new(
            self.untrusted.borrow().clone(),
            self.ssrf_policy.borrow().clone(),
        )
    }

    pub(crate) fn set_ssrf_policy(&self, next: crate::ssrf::SsrfPolicy) {
        if **self.ssrf_policy.borrow() == next {
            return;
        }
        let proxy_url = self.global_proxy_url();
        self.ssrf_policy.send_replace(std::sync::Arc::new(next));
        if let Ok(client) =
            build_untrusted_client(proxy_url.as_deref(), self.ssrf_policy.subscribe())
        {
            self.untrusted.send_replace(client);
        }
    }

    /// Read at dispatch, including on turns accepted by a pre-reload router.
    pub(crate) fn global_proxy_url(&self) -> Option<String> {
        self.global.borrow().proxy_url.clone()
    }

    pub(crate) fn replace_global(&self, url: Option<&str>) -> Result<(), String> {
        let untrusted = build_untrusted_client(url, self.ssrf_policy.subscribe())?;
        self.global.send_replace(GlobalClient::new(url)?);
        self.untrusted.send_replace(untrusted);
        Ok(())
    }

    pub fn reset_pools(&self) -> Result<(), String> {
        self.replace_global(self.global_proxy_url().as_deref())?;
        self.per_proxy.clear();
        Ok(())
    }

    pub(crate) fn retire_idle_proxies(&self) {
        // The affinity sweep interval is configurable. Keep client lifetimes
        // independent of it; reqwest expires the actual idle sockets sooner.
        let now = proxy_clock_secs();
        self.per_proxy.retain(|_, entry| {
            now.saturating_sub(entry.last_used_secs.load(Ordering::Relaxed)) < 300
        });
    }

    /// PX6 resolution: custom channel proxy wins, then the node-global client.
    /// Cached clients are immutable after construction; a changed channel URL simply
    /// resolves to a different cached entry on the next call. Construction failure
    /// fails closed instead of falling back to a different egress path.
    pub fn for_channel_proxy(&self, proxy_url: Option<&str>) -> Result<reqwest::Client, String> {
        let Some(proxy_url) = proxy_url.map(str::trim).filter(|value| !value.is_empty()) else {
            return Ok(self.global_client());
        };
        if let Some(entry) = self.per_proxy.get(proxy_url) {
            entry
                .last_used_secs
                .store(proxy_clock_secs(), Ordering::Relaxed);
            return Ok(entry.client.clone());
        }
        let entry = self
            .per_proxy
            .entry(proxy_url.to_owned())
            .or_try_insert_with(|| {
                let url = parse_channel_proxy_url(proxy_url)?;
                let resolve_socks_locally = url.scheme() == "socks5";
                let proxy =
                    reqwest::Proxy::all(url).map_err(|_| "cannot configure the Channel proxy")?;
                build_client(Some(proxy), resolve_socks_locally).map(|client| ProxyClient {
                    client,
                    last_used_secs: AtomicU64::new(proxy_clock_secs()),
                })
            })?;
        Ok(entry.client.clone())
    }
}
