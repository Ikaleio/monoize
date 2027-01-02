use super::{SettingsStore, SystemSettings};
use axum::http::StatusCode;
use monoize_core::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MASK: &str = "__set__";

/// The configured identity slot is independent of its display name.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Apple,
    Google,
    Github,
    Linuxdo,
    Telegram,
    Oidc,
}

impl Provider {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Apple => "apple",
            Self::Google => "google",
            Self::Github => "github",
            Self::Linuxdo => "linuxdo",
            Self::Telegram => "telegram",
            Self::Oidc => "oidc",
        }
    }

    pub(crate) fn issuer(self, config: &ProviderConfig) -> &str {
        match self {
            Self::Apple => "https://appleid.apple.com",
            Self::Google => "https://accounts.google.com",
            Self::Github => "https://github.com",
            Self::Linuxdo => "https://connect.linux.do",
            Self::Telegram => "https://oauth.telegram.org",
            Self::Oidc => &config.issuer,
        }
    }
}

/// Stored per provider. Dashboard responses replace every configured secret with a marker.
#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderConfig {
    pub enabled: bool,
    pub signup: bool,
    pub client_id: String,
    pub client_secret: String,
    pub issuer: String,
    pub name: String,
    pub min_trust_level: u8,
    pub team_id: String,
    pub key_id: String,
}

impl std::fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderConfig")
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}

/// Registration methods are separate from whether a site is open or invite-only.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct OAuthSettings {
    pub password_signup: bool,
    pub providers: BTreeMap<Provider, ProviderConfig>,
}

impl Default for OAuthSettings {
    fn default() -> Self {
        Self {
            password_signup: true,
            providers: BTreeMap::new(),
        }
    }
}

/// Only button metadata is public.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct LoginProvider {
    pub id: Provider,
    pub name: String,
    pub signup: bool,
}

impl OAuthSettings {
    pub(crate) fn public(&self) -> Vec<LoginProvider> {
        self.providers
            .iter()
            .filter(|(_, config)| config.enabled)
            .map(|(&id, config)| LoginProvider {
                id,
                name: config.name.clone(),
                signup: config.signup,
            })
            .collect()
    }

    pub(crate) fn mask(&mut self) {
        for config in self.providers.values_mut() {
            if !config.client_secret.is_empty() {
                config.client_secret = MASK.to_owned();
            }
        }
    }

    pub(crate) fn enabled(&self, id: Provider) -> Option<&ProviderConfig> {
        self.providers.get(&id).filter(|config| config.enabled)
    }

    pub(crate) fn decode(raw: &str) -> Result<Self, String> {
        serde_json::from_str(raw).map_err(|_| "invalid OAuth settings".into())
    }
}

fn invalid(code: &'static str) -> AppError {
    AppError::new(
        StatusCode::BAD_REQUEST,
        code,
        "invalid sign-in configuration",
    )
    .with_param("oauth")
}

pub(crate) fn valid_endpoint(url: &reqwest::Url) -> bool {
    (url.scheme() == "https" || (url.scheme() == "http" && url.host_str() == Some("localhost")))
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

impl ProviderConfig {
    fn prepare(&mut self, id: Provider, previous: Option<&Self>) -> AppResult<()> {
        for value in [
            &mut self.client_id,
            &mut self.client_secret,
            &mut self.name,
            &mut self.team_id,
            &mut self.key_id,
            &mut self.issuer,
        ] {
            *value = value.trim().to_owned();
        }
        if self.client_secret == MASK {
            let old = previous.ok_or_else(|| invalid("oauth_secret_required"))?;
            if self.issuer != old.issuer
                || self.client_id != old.client_id
                || self.team_id != old.team_id
                || self.key_id != old.key_id
            {
                return Err(invalid("oauth_secret_required"));
            }
            self.client_secret.clone_from(&old.client_secret);
        }
        if !self.enabled {
            return Ok(());
        }
        if self.client_id.is_empty()
            || self.client_secret.is_empty()
            || self.min_trust_level > 4
            || self.name.chars().count() > 40
        {
            return Err(invalid("oauth_config"));
        }
        if id == Provider::Oidc
            && !reqwest::Url::parse(&self.issuer)
                .is_ok_and(|url| valid_endpoint(&url) && url.query().is_none())
        {
            return Err(invalid("oauth_issuer"));
        }
        if id == Provider::Apple
            && (self.team_id.is_empty()
                || self.key_id.is_empty()
                || jsonwebtoken::EncodingKey::from_ec_pem(self.client_secret.as_bytes()).is_err())
        {
            return Err(invalid("oauth_apple_key"));
        }
        Ok(())
    }
}

impl SystemSettings {
    pub(crate) fn apply_oauth(&mut self, change: Option<OAuthSettings>) -> AppResult<()> {
        if let Some(mut next) = change {
            for (&id, config) in next.providers.iter_mut() {
                config.prepare(id, self.oauth.providers.get(&id))?;
            }
            self.oauth = next;
        }
        if self.oauth.providers.values().any(|config| config.enabled) {
            let url = reqwest::Url::parse(&self.site_public_origin)
                .ok()
                .filter(valid_endpoint)
                .ok_or_else(|| invalid("oauth_origin").with_param("site_public_origin"))?;
            if self.oauth.enabled(Provider::Apple).is_some()
                && (url.scheme() != "https"
                    || url
                        .domain()
                        .is_none_or(|name| !name.contains('.') || name.ends_with(".localhost")))
            {
                return Err(invalid("oauth_apple_origin").with_param("site_public_origin"));
            }
        }
        if self.registration_mode != super::RegistrationMode::Closed
            && !self.oauth.password_signup
            && !self.oauth.providers.values().any(|p| p.enabled && p.signup)
        {
            return Err(invalid("oauth_signup_required"));
        }
        Ok(())
    }
}

impl SettingsStore {
    pub(crate) async fn oauth_settings(&self) -> Result<OAuthSettings, String> {
        self.get("oauth")
            .await?
            .as_deref()
            .map(OAuthSettings::decode)
            .transpose()
            .map(Option::unwrap_or_default)
    }
}
