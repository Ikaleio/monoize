use crate::settings::smtp::SmtpSettings;
use base64::{Engine, engine::general_purpose::STANDARD};
use lettre::{
    Message,
    transport::smtp::{
        self,
        authentication::{Credentials, DEFAULT_MECHANISMS},
        client::{AsyncSmtpConnection, AsyncTokioStream, TlsParameters},
        commands::{Data, Mail, Rcpt},
        extension::{ClientId, Extension, MailParameter},
    },
};
use monoize_core::{
    egress::Egress,
    tunnel::{self, BoxedIo},
};
use rustls::CertificateError;
use std::{
    error::Error,
    fmt, io,
    net::SocketAddr,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_util::compat::FuturesAsyncReadCompatExt;

pub(crate) struct Failure {
    pub stage: &'static str,
    pub reason: Option<&'static str>,
    detail: String,
}

impl Failure {
    pub(super) fn at<T: fmt::Display>(stage: &'static str) -> impl FnOnce(T) -> Self {
        move |error| Self {
            stage,
            reason: None,
            detail: error.to_string(),
        }
    }

    fn tls(error: smtp::Error) -> Self {
        let source = std::iter::successors(error.source(), |&e| e.source())
            .find_map(|e| e.downcast_ref::<io::Error>())
            .and_then(io::Error::get_ref)
            .and_then(|e| e.downcast_ref::<rustls::Error>());
        let reason = match source {
            Some(rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer)) => {
                Some("unknown_issuer")
            }
            Some(rustls::Error::InvalidCertificate(
                CertificateError::Expired | CertificateError::ExpiredContext { .. },
            )) => Some("expired"),
            Some(rustls::Error::InvalidCertificate(
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
            )) => Some("hostname_mismatch"),
            _ => None,
        };
        let detail = source.map_or_else(|| error.to_string(), ToString::to_string);
        Self {
            stage: "tls",
            reason,
            detail,
        }
    }

    // A server may quote the rejected command, including its AUTH payload.
    pub(crate) fn redacted(&self, smtp: &SmtpSettings, to: &str) -> String {
        let mut detail = self.detail.clone();
        let password = &smtp.smtp_password;
        let username = &smtp.smtp_username;
        let mut secrets = vec![to.to_string(), smtp.smtp_from.clone()];
        if let Ok(mailbox) = smtp.smtp_from.parse::<lettre::message::Mailbox>() {
            secrets.push(mailbox.email.to_string());
        }
        if !password.is_empty() {
            secrets.extend([
                password.clone(),
                STANDARD.encode(password),
                STANDARD.encode(format!("\0{username}\0{password}")),
            ]);
        }
        if let Ok(url) = reqwest::Url::parse(&smtp.smtp_proxy_url)
            && let Some(raw) = url.password()
        {
            let decode = |value: &str| {
                percent_encoding::percent_decode_str(value)
                    .decode_utf8_lossy()
                    .into_owned()
            };
            let password = decode(raw);
            secrets.extend([
                raw.to_string(),
                STANDARD.encode(format!("{}:{password}", decode(url.username()))),
                password,
            ]);
        }
        secrets.sort_unstable_by_key(|v| std::cmp::Reverse(v.len()));
        for secret in secrets.into_iter().filter(|s| !s.is_empty()) {
            detail = detail.replace(&secret, "[redacted]");
        }
        let mut clean = String::with_capacity(detail.len().min(512));
        let mut prev_space = false;
        let mut count = 0usize;
        for ch in detail.chars() {
            let mapped = if ch == '\r' || ch == '\n' {
                ' '
            } else if ch.is_control() {
                continue;
            } else {
                ch
            };
            if mapped == ' ' {
                if prev_space || clean.is_empty() {
                    continue;
                }
                prev_space = true;
            } else {
                prev_space = false;
            }
            clean.push(mapped);
            count += 1;
            if count >= 512 {
                break;
            }
        }
        clean.trim_end().to_owned()
    }
}

struct Transport(BoxedIo);

impl fmt::Debug for Transport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SMTP transport")
    }
}

impl AsyncTokioStream for Transport {
    fn peer_addr(&self) -> io::Result<SocketAddr> {
        // A remotely resolved proxy target has no local socket address.
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl AsyncRead for Transport {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}
impl AsyncWrite for Transport {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

#[expect(
    deprecated,
    reason = "lettre's only implicit TLS upgrade for an already tunneled socket"
)]
async fn implicit_tls(
    stream: Box<Transport>,
    tls: TlsParameters,
) -> Result<Box<Transport>, Failure> {
    let mut io = smtp::client::AsyncNetworkStream::use_existing_tokio1(stream);
    io.upgrade_tls(tls).await.map_err(Failure::tls)?;
    Ok(Box::new(Transport(Box::new(io.compat()))))
}

async fn connect(smtp: &SmtpSettings) -> Result<AsyncSmtpConnection, Failure> {
    let host = smtp.smtp_host.trim_matches(['[', ']']);
    let egress = Egress::new(Some(&smtp.smtp_proxy_url), None);
    let io = tunnel::connect(host, smtp.smtp_port, &egress)
        .await
        .map_err(|e| {
            let stage = if e.auth_failed {
                "proxy_auth"
            } else if egress.proxy.is_some() {
                "proxy_connect"
            } else {
                "smtp_connect"
            };
            Failure::at(stage)(e.proxy_reply.unwrap_or(e.message))
        })?;
    let tls = || {
        tunnel::ensure_rustls_crypto_provider();
        TlsParameters::builder(host.to_owned())
            .dangerous_accept_invalid_certs(smtp.smtp_accept_invalid_certs)
            .dangerous_accept_invalid_hostnames(smtp.smtp_accept_invalid_certs)
            .build_rustls()
            .map_err(Failure::tls)
    };
    let id = ClientId::default();
    let stream = Box::new(Transport(io));
    let (stream, upgrade) = match smtp.smtp_security.as_str() {
        "none" => (stream, None),
        "starttls" => (stream, Some(tls()?)),
        _ => (implicit_tls(stream, tls()?).await?, None),
    };
    let mut conn = AsyncSmtpConnection::connect_with_transport(stream, &id)
        .await
        .map_err(Failure::at("smtp_connect"))?;
    if let Some(tls) = upgrade {
        conn.starttls(tls, &id).await.map_err(Failure::tls)?;
    }
    if !smtp.smtp_username.is_empty() {
        let credentials = Credentials::new(smtp.smtp_username.clone(), smtp.smtp_password.clone());
        conn.auth(DEFAULT_MECHANISMS, &credentials)
            .await
            .map_err(Failure::at("smtp_auth"))?;
    }
    Ok(conn)
}

pub(super) async fn deliver(smtp: &SmtpSettings, message: Message) -> Result<(), Failure> {
    let mut conn = connect(smtp).await?;
    // Use lettre's individual commands to distinguish sender and recipient errors.
    let envelope = message.envelope();
    let from = envelope.from().cloned();
    let to = &envelope.to()[0];
    let mut params = Vec::new();
    if !AsRef::<str>::as_ref(to).is_ascii()
        || from
            .as_ref()
            .is_some_and(|v| !AsRef::<str>::as_ref(v).is_ascii())
    {
        if !conn.server_info().supports_feature(Extension::SmtpUtfEight) {
            return Err(Failure::at("recipient_rejected")(
                "mail server does not support SMTPUTF8",
            ));
        }
        params.push(MailParameter::SmtpUtfEight);
    }
    conn.command(Mail::new(from, params))
        .await
        .map_err(Failure::at("sender_rejected"))?;
    conn.command(Rcpt::new(to.clone(), vec![]))
        .await
        .map_err(Failure::at("recipient_rejected"))?;
    let response = conn
        .command(Data)
        .await
        .map_err(Failure::at("recipient_rejected"))?;
    if !response.has_code(354) {
        return Err(Failure::at("recipient_rejected")(
            "unexpected response to DATA",
        ));
    }
    let response = conn
        .message(&message.formatted())
        .await
        .map_err(Failure::at("recipient_rejected"))?;
    if !response.has_code(250) {
        return Err(Failure::at("recipient_rejected")("message not accepted"));
    }
    let _ = conn.quit().await;
    Ok(())
}
