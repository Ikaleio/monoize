use super::SystemSettings;
use axum::http::StatusCode;
use lettre::message::Mailbox;
use monoize_core::error::{AppError, AppResult};
use monoize_core::http_clients::parse_channel_proxy_url;
use serde::{Deserialize, Serialize};

const SET: &str = "__set__";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmtpSettings {
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_security: String,
    pub smtp_accept_invalid_certs: bool,
    pub smtp_username: String,
    pub smtp_password: String,
    pub smtp_from: String,
    pub smtp_proxy_url: String,
}

impl Default for SmtpSettings {
    fn default() -> Self {
        Self {
            smtp_host: String::new(),
            smtp_port: 465,
            smtp_security: "tls".into(),
            smtp_accept_invalid_certs: false,
            smtp_username: String::new(),
            smtp_password: String::new(),
            smtp_from: String::new(),
            smtp_proxy_url: String::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct SmtpUpdate {
    smtp_host: Option<String>,
    smtp_port: Option<u16>,
    smtp_security: Option<String>,
    smtp_accept_invalid_certs: Option<bool>,
    smtp_username: Option<String>,
    smtp_password: Option<String>,
    smtp_from: Option<String>,
    smtp_proxy_url: Option<String>,
}

fn invalid(param: &str, message: impl Into<String>) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "invalid_request", message).with_param(param)
}

fn parse_proxy(raw: &str) -> AppResult<Option<reqwest::Url>> {
    if raw.is_empty() {
        return Ok(None);
    }
    parse_channel_proxy_url(raw)
        .map(Some)
        .map_err(|message| invalid("smtp_proxy_url", message))
}

fn is_valid_smtp_host(host: &str) -> bool {
    if host.contains(['/', '@', '?', '#', '\\'])
        || host.contains(char::is_whitespace)
        || host.contains(char::is_control)
    {
        return false;
    }
    if host.contains(['[', ']']) {
        return host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .is_some_and(|inner| inner.parse::<std::net::Ipv6Addr>().is_ok());
    }
    if host.contains(':') {
        return host.parse::<std::net::Ipv6Addr>().is_ok();
    }
    true
}

impl SmtpSettings {
    pub(super) fn decode(&mut self, key: &str, value: String) -> Result<(), String> {
        match key {
            "smtp_host" => self.smtp_host = value.trim().to_owned(),
            "smtp_port" => self.smtp_port = value.parse().map_err(|_| "invalid smtp_port")?,
            "smtp_security" => self.smtp_security = value,
            "smtp_accept_invalid_certs" => self.smtp_accept_invalid_certs = value == "true",
            "smtp_username" => self.smtp_username = value,
            "smtp_password" => self.smtp_password = value,
            "smtp_from" => self.smtp_from = value.trim().to_owned(),
            "smtp_proxy_url" => self.smtp_proxy_url = value,
            _ => {}
        }
        Ok(())
    }

    pub(super) fn values(&self) -> [(&'static str, String); 8] {
        [
            ("smtp_host", self.smtp_host.clone()),
            ("smtp_port", self.smtp_port.to_string()),
            ("smtp_security", self.smtp_security.clone()),
            (
                "smtp_accept_invalid_certs",
                self.smtp_accept_invalid_certs.to_string(),
            ),
            ("smtp_username", self.smtp_username.clone()),
            ("smtp_password", self.smtp_password.clone()),
            ("smtp_from", self.smtp_from.clone()),
            ("smtp_proxy_url", self.smtp_proxy_url.clone()),
        ]
    }

    fn masked_proxy(&self) -> String {
        let Ok(mut url) = parse_channel_proxy_url(&self.smtp_proxy_url) else {
            return String::new();
        };
        if url.password().is_some() {
            let _ = url.set_password(Some(SET));
        }
        url.into()
    }

    pub(crate) fn mask(&mut self) {
        if !self.smtp_password.is_empty() {
            self.smtp_password = SET.into();
        }
        self.smtp_proxy_url = self.masked_proxy();
    }

    pub(crate) fn apply(&mut self, input: SmtpUpdate) -> AppResult<()> {
        let host = input
            .smtp_host
            .as_deref()
            .map(str::trim)
            .unwrap_or(&self.smtp_host);
        let insecure = input
            .smtp_accept_invalid_certs
            .unwrap_or(self.smtp_accept_invalid_certs);
        let proxy = if let Some(value) = input.smtp_proxy_url {
            let parsed = parse_proxy(value.trim())?;
            let canonical = parsed.as_ref().map_or("", reqwest::Url::as_str);
            if canonical == self.masked_proxy() {
                None
            } else if parsed.as_ref().is_some_and(|u| u.password() == Some(SET)) {
                return Err(invalid(
                    "smtp_proxy_url",
                    "enter the full proxy URL with its password",
                ));
            } else {
                Some(canonical.to_owned())
            }
        } else {
            None
        };
        if !host.is_empty() && !is_valid_smtp_host(host) {
            return Err(invalid(
                "smtp_host",
                "enter a host name or IP address without a port",
            ));
        }
        // Never forward a saved secret to a different server via save or test.
        if let Some(password) = input.smtp_password.filter(|v| v != SET) {
            self.smtp_password = password;
        } else if !self.smtp_password.is_empty()
            && !host.is_empty()
            && !host.eq_ignore_ascii_case(&self.smtp_host)
        {
            return Err(invalid(
                "smtp_password",
                "enter the password for the new mail server",
            ));
        }
        if let Some(host) = input.smtp_host {
            self.smtp_host = host.trim().to_owned();
        }
        if let Some(proxy) = proxy {
            self.smtp_proxy_url = proxy;
        }
        self.smtp_accept_invalid_certs = insecure;
        if let Some(port) = input.smtp_port {
            self.smtp_port = port;
        }
        if self.smtp_port == 0 {
            return Err(invalid("smtp_port", "use a port from 1 to 65535"));
        }
        if let Some(security) = input.smtp_security {
            self.smtp_security = security;
        }
        if !matches!(self.smtp_security.as_str(), "tls" | "starttls" | "none") {
            return Err(invalid("smtp_security", "choose tls, starttls or none"));
        }
        if let Some(username) = input.smtp_username {
            self.smtp_username = username.trim().to_owned();
        }
        if self.smtp_username.is_empty() != self.smtp_password.is_empty() {
            let field = if self.smtp_username.is_empty() {
                "smtp_username"
            } else {
                "smtp_password"
            };
            return Err(invalid(
                field,
                "enter both SMTP credentials or leave both blank",
            ));
        }
        if let Some(from) = input.smtp_from {
            self.smtp_from = from.trim().to_owned();
        }
        if !self.smtp_from.is_empty()
            && (self.smtp_from.contains(char::is_control)
                || self.smtp_from.parse::<Mailbox>().is_err())
        {
            return Err(invalid("smtp_from", "enter a valid sender address"));
        }
        Ok(())
    }

    pub(crate) fn require_smtp(&self) -> AppResult<()> {
        if self.smtp_host.is_empty() {
            return Err(not_configured("smtp_host", "enter an SMTP host first"));
        }
        if self.smtp_from.is_empty() {
            return Err(not_configured("smtp_from", "enter a sender address first"));
        }
        Ok(())
    }
}

fn not_configured(param: &str, message: &'static str) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "email_not_configured", message).with_param(param)
}

impl SystemSettings {
    pub(crate) fn require_email(&self) -> AppResult<()> {
        self.smtp.require_smtp()?;
        if self.recharge_public_origin.is_empty() {
            return Err(not_configured(
                "recharge_public_origin",
                "set the public site URL first",
            ));
        }
        Ok(())
    }
}
