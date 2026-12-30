use crate::egress::{self, Egress, IpVersion};
use crate::http_clients::{parse_channel_proxy_url, proxy_credentials};
use rustls::pki_types::ServerName;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_socks::IntoTargetAddr;
use tokio_socks::tcp::Socks5Stream;

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T> Stream for T where T: AsyncRead + AsyncWrite + Unpin + Send {}
pub type BoxedIo = Box<dyn Stream + Sync>;

#[derive(Debug)]
pub struct TunnelError {
    pub message: String,
    pub http_status: Option<u16>,
    pub auth_failed: bool,
    pub proxy_reply: Option<String>,
}

impl TunnelError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            http_status: None,
            auth_failed: false,
            proxy_reply: None,
        }
    }
}

pub fn ensure_rustls_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub async fn connect(host: &str, port: u16, egress: &Egress) -> Result<BoxedIo, TunnelError> {
    let host = host.trim_matches(['[', ']']);
    if let Some(proxy) = &egress.proxy {
        return Box::pin(connect_via_proxy(host, port, proxy, egress.ip)).await;
    }
    let tcp = dial(host, port, egress.ip).await?;
    let _ = tcp.set_nodelay(true);
    Ok(Box::new(tcp))
}

async fn resolve(
    host: &str,
    port: u16,
    ip: Option<IpVersion>,
) -> Result<Vec<SocketAddr>, TunnelError> {
    egress::lookup(host, port, ip)
        .await
        .map_err(|error| TunnelError::new(error.to_string()))
}

async fn dial(host: &str, port: u16, ip: Option<IpVersion>) -> Result<TcpStream, TunnelError> {
    TcpStream::connect(resolve(host, port, ip).await?.as_slice())
        .await
        .map_err(|error| TunnelError::new(error.to_string()))
}

async fn connect_via_proxy(
    target_host: &str,
    target_port: u16,
    proxy_url: &str,
    ip: Option<IpVersion>,
) -> Result<BoxedIo, TunnelError> {
    let proxy = parse_channel_proxy_url(proxy_url).map_err(TunnelError::new)?;
    let proxy_host = proxy
        .host_str()
        .ok_or_else(|| TunnelError::new("proxy URL is missing a host"))?
        .trim_matches(['[', ']']);
    let proxy_port = proxy
        .port_or_known_default()
        .ok_or_else(|| TunnelError::new("proxy URL is missing a port"))?;
    let tcp = dial(proxy_host, proxy_port, ip).await?;
    let _ = tcp.set_nodelay(true);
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
) -> Result<BoxedIo, TunnelError> {
    let host = host.trim_matches(['[', ']']);
    let target = if proxy.scheme() == "socks5" {
        resolve(host, port, ip)
            .await?
            .first()
            .copied()
            .ok_or_else(|| TunnelError::new("upstream host resolved to no addresses"))?
            .into_target_addr()
    } else {
        (host, port).into_target_addr()
    }
    .map_err(|err| TunnelError::new(err.to_string()))?;
    let credentials = proxy_credentials(proxy).map_err(TunnelError::new)?;
    let stream = match credentials {
        Some((username, password)) => {
            Socks5Stream::connect_with_password_and_socket(stream, target, &username, &password)
                .await
        }
        None => Socks5Stream::connect_with_socket(stream, target).await,
    }
    .map_err(|err| TunnelError {
        auth_failed: matches!(
            err,
            tokio_socks::Error::PasswordAuthFailure(_)
                | tokio_socks::Error::NoAcceptableAuthMethods
                | tokio_socks::Error::AuthorizationRequired
                | tokio_socks::Error::UnknownAuthMethod
                | tokio_socks::Error::InvalidAuthValues(_)
        ),
        ..TunnelError::new(format!("SOCKS5 tunnel failed: {err}"))
    })?;
    Ok(Box::new(stream.into_inner()))
}

async fn http_connect<S>(
    mut stream: S,
    host: &str,
    port: u16,
    proxy_auth: Option<&str>,
) -> Result<BoxedIo, TunnelError>
where
    S: Stream + Sync + 'static,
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
        .map_err(|err| TunnelError::new(err.to_string()))?;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 256];
    loop {
        let n = stream
            .read(&mut tmp)
            .await
            .map_err(|err| TunnelError::new(err.to_string()))?;
        if n == 0 {
            return Err(TunnelError::new("proxy closed during CONNECT"));
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
        if buf.len() > 8192 {
            return Err(TunnelError::new("proxy CONNECT response is too large"));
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

pub async fn tls_connect(
    stream: impl Stream + Sync + 'static,
    host: &str,
) -> Result<BoxedIo, TunnelError> {
    let connector = TlsConnector::from(rustls_client_config());
    let server_name = ServerName::try_from(host.to_string())
        .map_err(|err| TunnelError::new(format!("invalid TLS host {host}: {err}")))?;
    let tls = connector
        .connect(server_name, stream)
        .await
        .map_err(|err| TunnelError::new(err.to_string()))?;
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

fn proxy_basic_auth(proxy: &reqwest::Url) -> Result<Option<String>, TunnelError> {
    Ok(proxy_credentials(proxy)
        .map_err(TunnelError::new)?
        .map(|(username, password)| {
            base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                format!("{username}:{password}"),
            )
        }))
}

fn connect_authority(host: &str, port: u16) -> String {
    let host = host.trim_matches(|c| c == '[' || c == ']');
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn connect_header_end(buf: &[u8]) -> Result<usize, TunnelError> {
    let Some(pos) = buf.windows(4).position(|window| window == b"\r\n\r\n") else {
        return Err(TunnelError::new(
            "proxy CONNECT response is missing a header terminator",
        ));
    };
    let header_end = pos + 4;
    let header_text = String::from_utf8_lossy(&buf[..header_end]);
    let status_line = header_text.lines().next().unwrap_or_default();
    let status = parse_http_status_line(status_line).unwrap_or(0);
    if status != 200 {
        return Err(TunnelError {
            message: format!("proxy CONNECT returned status {status}"),
            http_status: Some(status),
            auth_failed: status == 407,
            proxy_reply: Some(status_line.to_string()),
        });
    }
    Ok(header_end)
}

fn parse_http_status_line(line: &str) -> Option<u16> {
    line.split_whitespace().nth(1)?.parse().ok()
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
