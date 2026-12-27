use super::wire::{
    BoxedIo, FrameIo, HEARTBEAT, HeartbeatState, TungsteniteResponsesWs, WireSocket, WsIo,
    ws_config,
};
use super::*;

use crate::egress::{self, Egress, IpVersion};
use crate::node_config::{parse_channel_proxy_url, proxy_credentials};
use crate::upstream::join_url;
use rustls::pki_types::ServerName;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::LazyLock;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_socks::IntoTargetAddr;
use tokio_socks::tcp::Socks5Stream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Response as HandshakeResponse;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue, Request};
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::{WebSocketStream, client_async_with_config};

pub fn ensure_rustls_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

#[derive(Debug, Clone)]
pub struct HandshakeError {
    pub message: String,
    pub http_status: Option<u16>,
    /// Allowlisted metadata (`x-request-id`, `retry-after`, rate limits, ...)
    /// from an upstream upgrade rejection. Boxed so `TurnOpenError` stays small.
    pub headers: Box<[(String, String)]>,
}

impl HandshakeError {
    pub(super) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            http_status: None,
            headers: Box::default(),
        }
    }

    fn with_status(message: impl Into<String>, http_status: u16) -> Self {
        Self {
            message: message.into(),
            http_status: Some(http_status),
            headers: Box::default(),
        }
    }

    /// The rejection headers in the form `AppError` forwards downstream.
    pub(crate) fn forwarded_headers(&self) -> crate::error::ForwardedHeaders {
        forwarded(&self.headers)
    }
}

fn forwarded(headers: &[(String, String)]) -> crate::error::ForwardedHeaders {
    headers
        .iter()
        .filter_map(|(name, value)| {
            Some((
                axum::http::HeaderName::from_bytes(name.as_bytes()).ok()?,
                axum::http::HeaderValue::from_str(value).ok()?,
            ))
        })
        .collect()
}

pub fn handshake_app_error(err: HandshakeError) -> AppError {
    let headers = err.forwarded_headers();
    let mut error = AppError::new(
        StatusCode::BAD_GATEWAY,
        "upstream_websocket_handshake_failed",
        err.message,
    )
    .with_type("server_error");
    error.forwarded_headers = headers;
    error
}

/// Why a live WebSocket dial produced no socket.
#[derive(Debug, Clone)]
pub(super) enum DialError {
    /// The Channel share or the node handshake budget stayed full for the
    /// whole dial timeout. This is local saturation, not an upstream verdict.
    Saturated,
    Handshake(HandshakeError),
}

impl DialError {
    /// The `monoize_responses_transport_total` path of the turn's fallback.
    pub(super) fn fallback_path(&self) -> &'static str {
        match self {
            Self::Saturated => "http_dial_saturated",
            Self::Handshake(_) => "handshake_fallback",
        }
    }

    pub(super) fn into_message(self) -> String {
        match self {
            Self::Saturated => "upstream WebSocket handshake capacity is saturated".into(),
            Self::Handshake(error) => error.message,
        }
    }

    /// Allowlisted headers of an upstream upgrade rejection.
    pub(crate) fn headers(&self) -> &[(String, String)] {
        match self {
            Self::Saturated => &[],
            Self::Handshake(error) => &error.headers,
        }
    }

    pub(super) fn forwarded_headers(&self) -> crate::error::ForwardedHeaders {
        forwarded(self.headers())
    }

    /// Saturation falls back to HTTP without a handshake error, which
    /// callers persist as missing WebSocket support for the Channel.
    pub(super) fn into_open_error(self, body: Value) -> TurnOpenError {
        match self {
            Self::Saturated => TurnOpenError::Cold(body),
            Self::Handshake(error) => TurnOpenError::Handshake { error, body },
        }
    }
}

/// Dials `target` under the Channel's live handshake budget, presenting
/// `turn_state` instead of any forwarded `x-codex-turn-state`.
pub(super) async fn connect_with_turn_state(
    target: &UpstreamWsTarget,
    turn_state: Option<&str>,
) -> Result<Box<dyn ResponsesWsSession>, DialError> {
    // The dial timeout includes the permit wait.
    let timeout_ms = target.timeout_ms.max(1);
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    let Some(_dial) = target.pool.dial_permit(&target.channel_id, deadline).await else {
        return Err(DialError::Saturated);
    };
    let mut overridden;
    let headers = if let Some(turn_state) = turn_state {
        overridden = target.headers.clone();
        overridden.retain(|(name, _)| !name.eq_ignore_ascii_case(TURN_STATE_HEADER));
        overridden.push((TURN_STATE_HEADER.to_string(), turn_state.to_string()));
        &overridden
    } else {
        &target.headers
    };
    let start = tokio::time::Instant::now();
    let result = connect_responses_websocket_by(
        &target.base_url,
        headers,
        &target.egress,
        deadline,
        timeout_ms,
    )
    .await;
    metrics::counter!("monoize_responses_ws_handshake_total", "result" => if result.is_ok() { "ok" } else { "error" }).increment(1);
    metrics::histogram!("monoize_responses_ws_handshake_seconds")
        .record(start.elapsed().as_secs_f64());
    result.map_err(DialError::Handshake)
}

pub(crate) async fn connect_responses_websocket(
    base_url: &str,
    headers: &[(String, String)],
    egress: &Egress,
    timeout_ms: u64,
) -> Result<Box<dyn ResponsesWsSession>, HandshakeError> {
    let timeout_ms = timeout_ms.max(1);
    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    connect_responses_websocket_by(base_url, headers, egress, deadline, timeout_ms).await
}

/// Upgrades by `deadline`. `timeout_ms` is the whole dial budget, including
/// any handshake-permit wait before this call; it only labels the error.
pub(super) async fn connect_responses_websocket_by(
    base_url: &str,
    headers: &[(String, String)],
    egress: &Egress,
    deadline: tokio::time::Instant,
    timeout_ms: u64,
) -> Result<Box<dyn ResponsesWsSession>, HandshakeError> {
    tokio::time::timeout_at(
        deadline,
        connect_websocket_inner(base_url, "/v1/responses", headers, egress),
    )
    .await
    .map_err(|_| {
        HandshakeError::new(format!(
            "upstream WebSocket upgrade timed out after {timeout_ms}ms"
        ))
    })?
}

pub(super) async fn connect_websocket_inner(
    base_url: &str,
    path: &str,
    headers: &[(String, String)],
    egress: &Egress,
) -> Result<Box<dyn ResponsesWsSession>, HandshakeError> {
    let wrap = |io| FrameIo::new(io, true);
    let upgraded = upgrade(base_url, path, headers, egress, ws_config(), wrap);
    let (stream, response) = Box::pin(upgraded).await?;
    let heartbeat = tokio::time::Instant::now() + HEARTBEAT;
    Ok(Box::new(TungsteniteResponsesWs {
        inner: WireSocket::from_client_stream(stream, Role::Client),
        turn_state: response_turn_state(&response),
        heartbeat_sleep: Box::pin(tokio::time::sleep_until(heartbeat)),
        heartbeat_state: HeartbeatState::Idle,
        close: None,
    }))
}

/// Connects and upgrades. `wrap` puts something between the socket and its codec.
pub(super) async fn upgrade<S: AsyncRead + AsyncWrite + Unpin>(
    base_url: &str,
    path: &str,
    headers: &[(String, String)],
    egress: &Egress,
    config: WebSocketConfig,
    wrap: impl FnOnce(BoxedIo) -> S,
) -> Result<(WebSocketStream<S>, HandshakeResponse), HandshakeError> {
    ensure_rustls_crypto_provider();
    let http_url = join_url(base_url, path);
    let ws_url = http_url_to_ws(&http_url)?;
    let request = build_upgrade_request(&ws_url, headers)?;
    let target =
        reqwest::Url::parse(&ws_url).map_err(|err| HandshakeError::new(err.to_string()))?;
    let use_tls = target.scheme() == "wss";
    let host = target
        .host_str()
        .ok_or_else(|| HandshakeError::new("missing WS host"))?
        .trim_matches(['[', ']']);
    let io: BoxedIo = if let Some(proxy_url) = &egress.proxy {
        Box::pin(connect_via_proxy(&target, proxy_url, egress.ip)).await?
    } else {
        let port = target
            .port_or_known_default()
            .ok_or_else(|| HandshakeError::new("missing WS port"))?;
        let tcp = dial(host, port, egress.ip).await?;
        let _ = tcp.set_nodelay(true);
        Box::new(tcp)
    };
    let io = if use_tls {
        Box::pin(tls_connect(io, host)).await?
    } else {
        io
    };
    let (stream, response) = client_async_with_config(request, wrap(io), Some(config))
        .await
        .map_err(classify_connect_error)?;
    ensure_switching_protocols(response.status().as_u16())?;
    Ok((stream, response))
}

fn build_upgrade_request(
    ws_url: &str,
    headers: &[(String, String)],
) -> Result<Request<()>, HandshakeError> {
    let mut request = ws_url
        .into_client_request()
        .map_err(|err| HandshakeError::new(err.to_string()))?;
    let mut beta = Vec::new();
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("openai-beta") {
            for token in value
                .split(',')
                .map(str::trim)
                .filter(|token| !token.is_empty())
            {
                if !beta.contains(&token) {
                    beta.push(token);
                }
            }
            continue;
        }
        let header_name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|err| HandshakeError::new(format!("invalid header name {name}: {err}")))?;
        // Tungstenite owns Host, Connection, Upgrade and the WebSocket key.
        // The first Authorization value belongs to the selected Channel.
        if request.headers().contains_key(&header_name)
            || matches!(
                header_name.as_str(),
                "content-length"
                    | "transfer-encoding"
                    | "accept-encoding"
                    | "cookie"
                    | "proxy-authorization"
            )
        {
            continue;
        }
        let header_value = HeaderValue::from_str(value).map_err(|err| {
            HandshakeError::new(format!("invalid header value for {name}: {err}"))
        })?;
        request.headers_mut().insert(header_name, header_value);
    }
    // The attempt chooses dialect-specific defaults before the handshake.
    if !beta.is_empty() {
        let value = HeaderValue::from_str(&beta.join(",")).map_err(|err| {
            HandshakeError::new(format!("invalid header value for openai-beta: {err}"))
        })?;
        request.headers_mut().insert("openai-beta", value);
    }
    Ok(request)
}

async fn resolve(
    host: &str,
    port: u16,
    ip: Option<IpVersion>,
) -> Result<Vec<SocketAddr>, HandshakeError> {
    egress::lookup(host, port, ip)
        .await
        .map_err(|error| HandshakeError::new(error.to_string()))
}

async fn dial(host: &str, port: u16, ip: Option<IpVersion>) -> Result<TcpStream, HandshakeError> {
    TcpStream::connect(resolve(host, port, ip).await?.as_slice())
        .await
        .map_err(|error| HandshakeError::new(error.to_string()))
}

async fn connect_via_proxy(
    target: &reqwest::Url,
    proxy_url: &str,
    ip: Option<IpVersion>,
) -> Result<BoxedIo, HandshakeError> {
    let proxy = parse_channel_proxy_url(proxy_url).map_err(HandshakeError::new)?;
    let proxy_host = proxy
        .host_str()
        .ok_or_else(|| HandshakeError::new("proxy URL is missing a host"))?
        .trim_matches(['[', ']']);
    let proxy_port = proxy
        .port_or_known_default()
        .ok_or_else(|| HandshakeError::new("proxy URL is missing a port"))?;
    let tcp = dial(proxy_host, proxy_port, ip).await?;
    let target_host = target
        .host_str()
        .ok_or_else(|| HandshakeError::new("upstream URL is missing a host"))?;
    let target_port = target
        .port_or_known_default()
        .ok_or_else(|| HandshakeError::new("upstream URL is missing a port"))?;

    let tunneled: BoxedIo = match proxy.scheme() {
        "socks5" | "socks5h" => socks5_connect(tcp, &proxy, target_host, target_port, ip).await?,
        "https" => {
            let proxy_auth = proxy_basic_auth(&proxy)?;
            let tls = tls_connect(tcp, proxy_host).await?;
            http_connect(tls, target_host, target_port, proxy_auth.as_deref()).await?
        }
        _ => {
            let proxy_auth = proxy_basic_auth(&proxy)?;
            http_connect(tcp, target_host, target_port, proxy_auth.as_deref()).await?
        }
    };
    Ok(tunneled)
}

async fn socks5_connect(
    stream: TcpStream,
    proxy: &reqwest::Url,
    host: &str,
    port: u16,
    ip: Option<IpVersion>,
) -> Result<BoxedIo, HandshakeError> {
    let host = host.trim_matches(['[', ']']);
    let target = if proxy.scheme() == "socks5" {
        resolve(host, port, ip)
            .await?
            .first()
            .copied()
            .ok_or_else(|| HandshakeError::new("upstream host resolved to no addresses"))?
            .into_target_addr()
    } else {
        (host, port).into_target_addr()
    }
    .map_err(|err| HandshakeError::new(err.to_string()))?;
    let credentials = proxy_credentials(proxy).map_err(HandshakeError::new)?;
    let stream = match credentials {
        Some((username, password)) => {
            Socks5Stream::connect_with_password_and_socket(stream, target, &username, &password)
                .await
        }
        None => Socks5Stream::connect_with_socket(stream, target).await,
    }
    .map_err(|err| HandshakeError::new(format!("SOCKS5 tunnel failed: {err}")))?;
    Ok(Box::new(stream.into_inner()))
}

async fn http_connect<S>(
    mut stream: S,
    host: &str,
    port: u16,
    proxy_auth: Option<&str>,
) -> Result<BoxedIo, HandshakeError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let authority = connect_authority(host, port);
    let mut request = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if let Some(auth) = proxy_auth {
        request.push_str("Proxy-Authorization: Basic ");
        request.push_str(auth);
        request.push_str("\r\n");
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|err| HandshakeError::new(err.to_string()))?;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 256];
    loop {
        let n = stream
            .read(&mut tmp)
            .await
            .map_err(|err| HandshakeError::new(err.to_string()))?;
        if n == 0 {
            return Err(HandshakeError::new("proxy closed during CONNECT"));
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
        if buf.len() > 8192 {
            return Err(HandshakeError::new("proxy CONNECT response is too large"));
        }
    }
    let header_end = connect_header_end(&buf)?;
    let leftover = buf[header_end..].to_vec();
    if leftover.is_empty() {
        Ok(Box::new(stream))
    } else {
        Ok(Box::new(PrefixedIo {
            prefix: leftover,
            offset: 0,
            inner: stream,
        }))
    }
}

struct PrefixedIo<S> {
    prefix: Vec<u8>,
    offset: usize,
    inner: S,
}

impl<S: AsyncRead + Unpin> AsyncRead for PrefixedIo<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.offset < self.prefix.len() {
            let remaining = &self.prefix[self.offset..];
            let n = remaining.len().min(buf.remaining());
            buf.put_slice(&remaining[..n]);
            self.offset += n;
            if self.offset == self.prefix.len() {
                self.prefix.clear();
                self.offset = 0;
            }
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for PrefixedIo<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<Result<usize, io::Error>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), io::Error>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), io::Error>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

async fn tls_connect(stream: impl WsIo + 'static, host: &str) -> Result<BoxedIo, HandshakeError> {
    let connector = TlsConnector::from(rustls_client_config());
    let server_name = ServerName::try_from(host.to_string())
        .map_err(|err| HandshakeError::new(format!("invalid TLS host {host}: {err}")))?;
    let tls = connector
        .connect(server_name, stream)
        .await
        .map_err(|err| HandshakeError::new(err.to_string()))?;
    Ok(Box::new(tls))
}

fn rustls_client_config() -> Arc<rustls::ClientConfig> {
    static CONFIG: LazyLock<Arc<rustls::ClientConfig>> = LazyLock::new(|| {
        ensure_rustls_crypto_provider();
        let mut roots = rustls::RootCertStore::empty();
        let native = rustls_native_certs::load_native_certs();
        for cert in native.certs {
            let _ = roots.add(cert);
        }
        Arc::new(
            rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth(),
        )
    });
    CONFIG.clone()
}

fn proxy_basic_auth(proxy: &reqwest::Url) -> Result<Option<String>, HandshakeError> {
    Ok(proxy_credentials(proxy)
        .map_err(HandshakeError::new)?
        .map(|(username, password)| {
            base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                format!("{username}:{password}"),
            )
        }))
}

fn http_url_to_ws(http_url: &str) -> Result<String, HandshakeError> {
    let url = reqwest::Url::parse(http_url).map_err(|err| HandshakeError::new(err.to_string()))?;
    let scheme = match url.scheme() {
        "http" => "ws",
        "https" => "wss",
        "ws" | "wss" => url.scheme(),
        other => {
            return Err(HandshakeError::new(format!(
                "unsupported upstream scheme {other}"
            )));
        }
    };
    let mut converted = url.clone();
    converted
        .set_scheme(scheme)
        .map_err(|_| HandshakeError::new("failed to convert upstream URL to WebSocket"))?;
    Ok(converted.to_string())
}

fn connect_authority(host: &str, port: u16) -> String {
    let host = host.trim_matches(|c| c == '[' || c == ']');
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn connect_header_end(buf: &[u8]) -> Result<usize, HandshakeError> {
    let Some(pos) = buf.windows(4).position(|window| window == b"\r\n\r\n") else {
        return Err(HandshakeError::new(
            "proxy CONNECT response is missing a header terminator",
        ));
    };
    let header_end = pos + 4;
    let header_text = String::from_utf8_lossy(&buf[..header_end]);
    let status_line = header_text.lines().next().unwrap_or_default();
    let status = parse_http_status_line(status_line).unwrap_or(0);
    if status != 200 {
        return Err(HandshakeError::with_status(
            format!("proxy CONNECT returned status {status}"),
            status,
        ));
    }
    Ok(header_end)
}

fn parse_http_status_line(line: &str) -> Option<u16> {
    line.split_whitespace().nth(1)?.parse().ok()
}

fn ensure_switching_protocols(status: u16) -> Result<(), HandshakeError> {
    if status == 101 {
        Ok(())
    } else {
        Err(HandshakeError::with_status(
            format!("upstream WebSocket upgrade returned {status}"),
            status,
        ))
    }
}

fn classify_connect_error(err: tokio_tungstenite::tungstenite::Error) -> HandshakeError {
    match err {
        tokio_tungstenite::tungstenite::Error::Http(response) => {
            let status = response.status().as_u16();
            HandshakeError {
                headers: crate::upstream::forwarded_response_headers(response.headers())
                    .into_iter()
                    .filter_map(|(name, value)| {
                        Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
                    })
                    .collect(),
                ..HandshakeError::with_status(
                    format!("upstream WebSocket upgrade returned {status}"),
                    status,
                )
            }
        }
        other => HandshakeError::new(other.to_string()),
    }
}

fn response_turn_state<B>(
    response: &tokio_tungstenite::tungstenite::http::Response<B>,
) -> Option<String> {
    response
        .headers()
        .get(TURN_STATE_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_authority_brackets_ipv6() {
        assert_eq!(connect_authority("::1", 443), "[::1]:443");
        assert_eq!(connect_authority("[::1]", 8080), "[::1]:8080");
        assert_eq!(
            connect_authority("proxy.example", 3128),
            "proxy.example:3128"
        );
    }

    #[test]
    fn connect_header_end_keeps_leftover_offset() {
        let mut buf = b"HTTP/1.1 200 Connection Established\r\n\r\nABC".to_vec();
        let end = connect_header_end(&buf).expect("200");
        assert_eq!(&buf[end..], b"ABC");
        buf = b"HTTP/1.1 502 Bad Gateway\r\n\r\n".to_vec();
        let err = connect_header_end(&buf).expect_err("502");
        assert_eq!(err.http_status, Some(502));
    }

    #[test]
    fn rustls_client_config_installs_crypto_provider() {
        ensure_rustls_crypto_provider();
        let _ = rustls_client_config();
    }
}
