//! OAuth 2 authorization-code sign-in for external identity providers.
//!
//! Supported providers: Linux DO Connect, GitHub, Google, and Telegram.
//! Protocol details follow each provider's official documentation and New API's
//! integrations (`oauth/linuxdo.go`, `oauth/github.go`, `oauth/oidc.go`,
//! `oauth/telegram.go`):
//!
//! - Linux DO: `connect.linux.do/oauth2/authorize`, Basic-auth token exchange,
//!   `connect.linux.do/api/user`, optional `trust_level` gate.
//! - GitHub: `github.com/login/oauth/authorize`, JSON token exchange,
//!   `api.github.com/user` with numeric `id` as the stable identifier.
//! - Google: `accounts.google.com/o/oauth2/v2/auth`, form token exchange,
//!   `openidconnect.googleapis.com/v1/userinfo` with `sub` as identifier.
//! - Telegram: `oauth.telegram.org/auth` with PKCE (S256), Basic-auth token
//!   exchange, and RS256/ES256 `id_token` verification against the JWKS.
//!
//! Credentials are configured per provider in `system_settings` (or via
//! `MONOIZE_<PROVIDER>_*` environment variables). A successful sign-in binds
//! the external user ID to a local account through `user_oauth_bindings`,
//! creating the local account on first sign-in when registration is open.

use super::extract::Json;
use super::session_helpers::require_admin;
use crate::app::AppState;
use crate::users::UserRole;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use dashmap::DashMap;
use monoize_core::error::{AppError, AppResult};
use rand_core::{OsRng, RngCore};
use sea_orm::ConnectionTrait;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const STATE_TTL: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OAuthProvider {
    LinuxDo,
    GitHub,
    Google,
    Telegram,
}

impl OAuthProvider {
    pub const ALL: [Self; 4] = [Self::LinuxDo, Self::GitHub, Self::Google, Self::Telegram];

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "linuxdo" => Some(Self::LinuxDo),
            "github" => Some(Self::GitHub),
            "google" => Some(Self::Google),
            "telegram" => Some(Self::Telegram),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::LinuxDo => "linuxdo",
            Self::GitHub => "github",
            Self::Google => "google",
            Self::Telegram => "telegram",
        }
    }

    fn settings_prefix(self) -> &'static str {
        match self {
            Self::LinuxDo => "linuxdo",
            Self::GitHub => "github",
            Self::Google => "google",
            Self::Telegram => "telegram",
        }
    }

    fn env_prefix(self) -> &'static str {
        match self {
            Self::LinuxDo => "MONOIZE_LINUXDO",
            Self::GitHub => "MONOIZE_GITHUB",
            Self::Google => "MONOIZE_GOOGLE",
            Self::Telegram => "MONOIZE_TELEGRAM",
        }
    }

    fn default_authorize_endpoint(self) -> &'static str {
        match self {
            Self::LinuxDo => "https://connect.linux.do/oauth2/authorize",
            Self::GitHub => "https://github.com/login/oauth/authorize",
            Self::Google => "https://accounts.google.com/o/oauth2/v2/auth",
            Self::Telegram => "https://oauth.telegram.org/auth",
        }
    }

    fn default_token_endpoint(self) -> &'static str {
        match self {
            Self::LinuxDo => "https://connect.linux.do/oauth2/token",
            Self::GitHub => "https://github.com/login/oauth/access_token",
            Self::Google => "https://oauth2.googleapis.com/token",
            Self::Telegram => "https://oauth.telegram.org/token",
        }
    }

    fn default_user_endpoint(self) -> &'static str {
        match self {
            Self::LinuxDo => "https://connect.linux.do/api/user",
            Self::GitHub => "https://api.github.com/user",
            Self::Google => "https://openidconnect.googleapis.com/v1/userinfo",
            Self::Telegram => "",
        }
    }

    fn default_jwks_endpoint(self) -> &'static str {
        match self {
            Self::Telegram => "https://oauth.telegram.org/.well-known/jwks.json",
            _ => "",
        }
    }

    fn default_issuer(self) -> &'static str {
        match self {
            Self::Telegram => "https://oauth.telegram.org",
            _ => "",
        }
    }

    fn scope(self) -> &'static str {
        match self {
            Self::LinuxDo => "",
            Self::GitHub => "read:user user:email",
            Self::Google => "openid email profile",
            Self::Telegram => "openid profile",
        }
    }

    fn uses_pkce(self) -> bool {
        matches!(self, Self::Telegram)
    }

    fn token_auth_style(self) -> TokenAuthStyle {
        match self {
            Self::LinuxDo | Self::Telegram => TokenAuthStyle::BasicForm,
            Self::GitHub => TokenAuthStyle::GitHubJson,
            Self::Google => TokenAuthStyle::Form,
        }
    }

    fn has_trust_level(self) -> bool {
        matches!(self, Self::LinuxDo)
    }
}

#[derive(Clone, Copy)]
enum TokenAuthStyle {
    BasicForm,
    GitHubJson,
    Form,
}

fn parse_provider(raw: &str) -> AppResult<OAuthProvider> {
    OAuthProvider::parse(raw)
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "unknown_provider", "unknown OAuth provider"))
}

struct OAuthState {
    created_at: Instant,
    provider: OAuthProvider,
    sharecode: String,
    code_verifier: Option<String>,
}

fn states() -> &'static DashMap<String, OAuthState> {
    static STATES: OnceLock<DashMap<String, OAuthState>> = OnceLock::new();
    STATES.get_or_init(DashMap::new)
}

fn prune_states() {
    let map = states();
    map.retain(|_, state| state.created_at.elapsed() < STATE_TTL);
}

#[derive(Clone, Debug)]
struct ProviderConfig {
    provider: OAuthProvider,
    enabled: bool,
    client_id: String,
    client_secret: String,
    min_trust_level: i32,
    redirect_uri_override: String,
    authorize_endpoint: String,
    token_endpoint: String,
    user_endpoint: String,
    jwks_endpoint: String,
    issuer: String,
}

fn env_override(env: &str, default: &str) -> String {
    std::env::var(env)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn env_or_setting(env: &str, setting: Option<String>) -> String {
    std::env::var(env)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or(setting)
        .unwrap_or_default()
}

fn is_truthy(raw: &str) -> bool {
    matches!(raw.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "on")
}

async fn load_config(state: &AppState, provider: OAuthProvider) -> Result<ProviderConfig, String> {
    let settings = &state.full_db().settings_store;
    let prefix = provider.settings_prefix();
    let env = provider.env_prefix();
    let enabled_raw = env_or_setting(
        &format!("{env}_ENABLED"),
        settings.get(&format!("{prefix}_oauth_enabled")).await?,
    );
    Ok(ProviderConfig {
        provider,
        enabled: is_truthy(&enabled_raw),
        client_id: env_or_setting(
            &format!("{env}_CLIENT_ID"),
            settings.get(&format!("{prefix}_client_id")).await?,
        ),
        client_secret: env_or_setting(
            &format!("{env}_CLIENT_SECRET"),
            settings.get(&format!("{prefix}_client_secret")).await?,
        ),
        min_trust_level: env_or_setting(
            &format!("{env}_MIN_TRUST_LEVEL"),
            settings.get(&format!("{prefix}_min_trust_level")).await?,
        )
        .parse()
        .unwrap_or(0),
        redirect_uri_override: env_or_setting(
            &format!("{env}_REDIRECT_URI"),
            settings.get(&format!("{prefix}_redirect_uri")).await?,
        ),
        authorize_endpoint: env_override(
            &format!("{env}_AUTH_ENDPOINT"),
            provider.default_authorize_endpoint(),
        ),
        token_endpoint: env_override(
            &format!("{env}_TOKEN_ENDPOINT"),
            provider.default_token_endpoint(),
        ),
        user_endpoint: env_override(
            &format!("{env}_USER_ENDPOINT"),
            provider.default_user_endpoint(),
        ),
        jwks_endpoint: env_override(
            &format!("{env}_JWKS_ENDPOINT"),
            provider.default_jwks_endpoint(),
        ),
        issuer: env_override(
            &format!("{env}_ISSUER"),
            provider.default_issuer(),
        ),
    })
}

fn origin_from_headers(headers: &HeaderMap) -> (String, String) {
    // Reverse proxies may rewrite Host to an internal address such as 127.0.0.1.
    // Allow pinning the public origin so callback URLs stay reachable by browsers.
    let pinned = std::env::var("MONOIZE_OAUTH_PUBLIC_ORIGIN")
        .ok()
        .or_else(|| std::env::var("MONOIZE_LINUXDO_PUBLIC_ORIGIN").ok());
    if let Some(origin) = pinned {
        let origin = origin.trim().trim_end_matches('/');
        if let Some(rest) = origin
            .strip_prefix("https://")
            .or_else(|| origin.strip_prefix("http://"))
        {
            let scheme = if origin.starts_with("https://") { "https" } else { "http" };
            let authority = rest.split('/').next().unwrap_or(rest).trim();
            if !authority.is_empty() {
                return (scheme.to_string(), authority.to_string());
            }
        }
    }
    let host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))
        .and_then(|value| value.to_str().ok())
        .unwrap_or("localhost:3000")
        .to_string();
    let forwarded = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim);
    let scheme = match forwarded {
        Some(proto) if !proto.is_empty() => proto.to_string(),
        _ if host.starts_with("127.0.0.1") || host.starts_with("localhost") => "http".to_string(),
        _ => "https".to_string(),
    };
    (scheme, host)
}

fn callback_url(config: &ProviderConfig, headers: &HeaderMap) -> String {
    if !config.redirect_uri_override.is_empty() {
        return config.redirect_uri_override.clone();
    }
    let (scheme, host) = origin_from_headers(headers);
    format!("{scheme}://{host}/api/dashboard/auth/oauth/{}/callback", config.provider.id())
}

fn frontend_url(headers: &HeaderMap, sharecode: &str, fragment: &str) -> String {
    let (scheme, host) = origin_from_headers(headers);
    let mut url = format!("{scheme}://{host}/");
    let sharecode = sharecode.trim();
    if !sharecode.is_empty() {
        url.push_str("?sharecode=");
        url.push_str(&percent_encode(sharecode));
    }
    url.push('#');
    url.push_str(fragment);
    url
}

fn internal_error(error: impl std::fmt::Display) -> AppError {
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        error.to_string(),
    )
}

fn oauth_error(message: &str) -> AppError {
    AppError::new(StatusCode::BAD_REQUEST, "oauth_error", message)
}

#[derive(Debug, Serialize)]
pub struct PublicOAuthProvider {
    pub provider: &'static str,
    pub enabled: bool,
    pub callback_url: String,
}

pub async fn public_providers(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let mut items = Vec::with_capacity(OAuthProvider::ALL.len());
    for provider in OAuthProvider::ALL {
        let config = load_config(&state, provider).await.map_err(internal_error)?;
        items.push(PublicOAuthProvider {
            provider: provider.id(),
            enabled: config.enabled && !config.client_id.is_empty() && !config.client_secret.is_empty(),
            callback_url: callback_url(&config, &headers),
        });
    }
    Ok(Json(items))
}

pub async fn public_config(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let provider = parse_provider(&provider)?;
    let config = load_config(&state, provider).await.map_err(internal_error)?;
    let ready = config.enabled && !config.client_id.is_empty() && !config.client_secret.is_empty();
    Ok(Json(PublicOAuthProvider {
        provider: provider.id(),
        enabled: ready,
        callback_url: callback_url(&config, &headers),
    }))
}

#[derive(Debug, Serialize)]
pub struct AdminOAuthConfig {
    pub provider: &'static str,
    pub enabled: bool,
    pub client_id: String,
    pub client_secret_configured: bool,
    pub min_trust_level: i32,
    pub redirect_uri: String,
    pub callback_url: String,
}

pub async fn admin_config(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    let provider = parse_provider(&provider)?;
    require_admin(&headers, &state).await?;
    let config = load_config(&state, provider).await.map_err(internal_error)?;
    let callback = callback_url(&config, &headers);
    Ok(Json(AdminOAuthConfig {
        provider: provider.id(),
        enabled: config.enabled,
        client_id: config.client_id,
        client_secret_configured: !config.client_secret.is_empty(),
        min_trust_level: config.min_trust_level,
        redirect_uri: config.redirect_uri_override,
        callback_url: callback,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateOAuthConfigRequest {
    pub enabled: bool,
    pub client_id: String,
    pub client_secret: Option<String>,
    #[serde(default)]
    pub min_trust_level: i32,
    pub redirect_uri: Option<String>,
}

pub async fn update_admin_config(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    headers: HeaderMap,
    Json(body): Json<UpdateOAuthConfigRequest>,
) -> AppResult<impl IntoResponse> {
    let provider = parse_provider(&provider)?;
    require_admin(&headers, &state).await?;
    let _update_guard = state.settings_update_lock.lock().await;
    let settings = &state.full_db().settings_store;
    let prefix = provider.settings_prefix();
    let client_id = body.client_id.trim();
    let client_secret = body
        .client_secret
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    let redirect_uri = body
        .redirect_uri
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    if body.enabled && client_id.is_empty() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Client ID is required when enabling OAuth",
        ));
    }
    if provider.has_trust_level() && (body.min_trust_level < 0 || body.min_trust_level > 4) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "minimum trust level must be between 0 and 4",
        ));
    }
    let entries: Vec<(String, String)> = vec![
        (format!("{prefix}_oauth_enabled"), body.enabled.to_string()),
        (format!("{prefix}_client_id"), client_id.to_string()),
        (format!("{prefix}_redirect_uri"), redirect_uri.to_string()),
    ];
    for (key, value) in entries {
        settings.set(&key, &value).await.map_err(internal_error)?;
    }
    if provider.has_trust_level() {
        settings
            .set(&format!("{prefix}_min_trust_level"), &body.min_trust_level.to_string())
            .await
            .map_err(internal_error)?;
    }
    if !client_secret.is_empty() {
        settings
            .set(&format!("{prefix}_client_secret"), &client_secret)
            .await
            .map_err(internal_error)?;
    }
    state.update_settings_changed.notify_one();
    drop(_update_guard);
    admin_config(State(state), Path(provider.id().to_string()), headers).await
}

#[derive(Debug, Deserialize)]
pub struct StartParams {
    #[serde(default)]
    pub sharecode: String,
}

fn random_url_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    OsRng.fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

fn pkce_s256(verifier: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest.as_ref())
}

pub async fn start(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    headers: HeaderMap,
    Query(params): Query<StartParams>,
) -> AppResult<impl IntoResponse> {
    let provider = parse_provider(&provider)?;
    let config = load_config(&state, provider).await.map_err(internal_error)?;
    if !config.enabled || config.client_id.is_empty() || config.client_secret.is_empty() {
        return Err(oauth_error("OAuth provider is not configured"));
    }
    prune_states();
    let state_token = random_url_token(24);
    let code_verifier = provider.uses_pkce().then(|| random_url_token(32));
    states().insert(
        state_token.clone(),
        OAuthState {
            created_at: Instant::now(),
            provider,
            sharecode: params.sharecode,
            code_verifier: code_verifier.clone(),
        },
    );
    let mut url = reqwest::Url::parse(&config.authorize_endpoint)
        .map_err(|error| oauth_error(&format!("invalid authorize endpoint: {error}")))?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("response_type", "code");
        query.append_pair("client_id", &config.client_id);
        query.append_pair("state", &state_token);
        query.append_pair("redirect_uri", &callback_url(&config, &headers));
        if !provider.scope().is_empty() {
            query.append_pair("scope", provider.scope());
        }
        if let Some(verifier) = code_verifier {
            query.append_pair("code_challenge", &pkce_s256(&verifier));
            query.append_pair("code_challenge_method", "S256");
        }
    }
    Ok(Json(json!({ "url": url.to_string() })))
}

#[derive(Debug, Deserialize)]
pub struct CallbackParams {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub error: String,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    id_token: String,
    #[serde(default)]
    error_description: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OAuthUserProfile {
    #[serde(default)]
    id: Option<serde_json::Value>,
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    login: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    preferred_username: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    trust_level: i32,
}

struct OAuthIdentity {
    provider_user_id: String,
    username: String,
    trust_level: Option<i32>,
}

fn callback_redirect(
    headers: &HeaderMap,
    provider: OAuthProvider,
    sharecode: &str,
    fragment: &str,
) -> Response {
    let fragment = if fragment.starts_with("oauth_") {
        format!("{fragment}&provider={}", provider.id())
    } else {
        fragment.to_string()
    };
    Redirect::to(&frontend_url(headers, sharecode, &fragment)).into_response()
}

fn error_redirect(
    headers: &HeaderMap,
    provider: OAuthProvider,
    sharecode: &str,
    code: &str,
    detail: &str,
) -> Response {
    let mut fragment = format!("oauth_error={code}");
    if !detail.is_empty() {
        fragment.push_str("&detail=");
        fragment.push_str(&percent_encode(detail));
    }
    callback_redirect(headers, provider, sharecode, &fragment)
}

async fn exchange_code(
    state: &AppState,
    config: &ProviderConfig,
    headers: &HeaderMap,
    code: &str,
    code_verifier: Option<&str>,
) -> Result<TokenResponse, String> {
    let redirect_uri = callback_url(config, headers);
    let request = match config.provider.token_auth_style() {
        TokenAuthStyle::BasicForm => {
            let mut form = vec![
                ("grant_type", "authorization_code".to_string()),
                ("code", code.to_string()),
                ("redirect_uri", redirect_uri.clone()),
            ];
            if config.provider == OAuthProvider::Telegram {
                form.push(("client_id", config.client_id.clone()));
                if let Some(verifier) = code_verifier {
                    form.push(("code_verifier", verifier.to_string()));
                }
            }
            state
                .http
                .post(&config.token_endpoint)
                .basic_auth(&config.client_id, Some(&config.client_secret))
                .header(header::ACCEPT, "application/json")
                .form(&form)
        }
        TokenAuthStyle::GitHubJson => {
            state
                .http
                .post(&config.token_endpoint)
                .header(header::ACCEPT, "application/json")
                .header(header::USER_AGENT, "monoize-oauth")
                .json(&json!({
                    "client_id": config.client_id,
                    "client_secret": config.client_secret,
                    "code": code,
                    "redirect_uri": redirect_uri,
                }))
        }
        TokenAuthStyle::Form => {
            state
                .http
                .post(&config.token_endpoint)
                .header(header::ACCEPT, "application/json")
                .form(&[
                    ("grant_type", "authorization_code"),
                    ("code", code),
                    ("client_id", config.client_id.as_str()),
                    ("client_secret", config.client_secret.as_str()),
                    ("redirect_uri", redirect_uri.as_str()),
                ])
        }
    };
    let response = request.send().await.map_err(|error| format!("token exchange failed: {error}"))?;
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("token endpoint returned {status}: {}", body.chars().take(300).collect::<String>()));
    }
    serde_json::from_str::<TokenResponse>(&body)
        .map_err(|error| format!("invalid token response: {error}"))
}

async fn fetch_user_identity(
    state: &AppState,
    config: &ProviderConfig,
    token: &TokenResponse,
) -> Result<OAuthIdentity, String> {
    match config.provider {
        OAuthProvider::Telegram => {
            if token.id_token.is_empty() {
                return Err("Telegram OAuth did not return an ID token".to_string());
            }
            let claims = verify_telegram_id_token(state, config, &token.id_token).await?;
            let user_id = claims
                .id
                .map(|value| value.to_string())
                .filter(|value| !value.is_empty() && value != "0")
                .or_else(|| claims.sub.clone())
                .ok_or_else(|| "invalid Telegram user identity".to_string())?;
            Ok(OAuthIdentity {
                provider_user_id: user_id,
                username: claims.preferred_username.unwrap_or(claims.name),
                trust_level: None,
            })
        }
        OAuthProvider::LinuxDo | OAuthProvider::GitHub | OAuthProvider::Google => {
            if token.access_token.is_empty() {
                return Err("OAuth provider did not return an access token".to_string());
            }
            let response = state
                .http
                .get(&config.user_endpoint)
                .bearer_auth(&token.access_token)
                .header(header::ACCEPT, "application/json")
                .header(header::USER_AGENT, "monoize-oauth")
                .send()
                .await
                .map_err(|error| format!("user info request failed: {error}"))?;
            if !response.status().is_success() {
                return Err(format!("user info endpoint returned {}", response.status()));
            }
            let profile: OAuthUserProfile = response
                .json()
                .await
                .map_err(|error| format!("invalid user info: {error}"))?;
            let provider_user_id = match config.provider {
                OAuthProvider::LinuxDo => profile.id.as_ref().and_then(serde_json::Value::as_i64)
                    .filter(|id| *id > 0)
                    .map(|id| id.to_string())
                    .ok_or_else(|| "invalid Linux DO user identity".to_string())?,
                OAuthProvider::GitHub => profile.id.as_ref().and_then(serde_json::Value::as_i64)
                    .filter(|id| *id > 0)
                    .map(|id| id.to_string())
                    .ok_or_else(|| "invalid GitHub user identity".to_string())?,
                OAuthProvider::Google => profile.sub.clone()
                    .filter(|sub| !sub.is_empty())
                    .ok_or_else(|| "invalid Google user identity".to_string())?,
                OAuthProvider::Telegram => unreachable!(),
            };
            let username = match config.provider {
                OAuthProvider::LinuxDo => if profile.username.is_empty() { profile.name.clone() } else { profile.username.clone() },
                OAuthProvider::GitHub => profile.login.clone(),
                OAuthProvider::Google => if profile.preferred_username.is_empty() { profile.name.clone() } else { profile.preferred_username.clone() },
                OAuthProvider::Telegram => unreachable!(),
            };
            Ok(OAuthIdentity {
                provider_user_id,
                username,
                trust_level: config.provider.has_trust_level().then_some(profile.trust_level),
            })
        }
    }
}

#[derive(Debug, Deserialize)]
struct Jwk {
    #[serde(default)]
    kty: String,
    #[serde(default)]
    kid: String,
    #[serde(default)]
    alg: String,
    #[serde(default)]
    n: String,
    #[serde(default)]
    e: String,
    #[serde(default)]
    x: String,
    #[serde(default)]
    y: String,
}

#[derive(Debug, Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}

#[derive(Debug, Deserialize)]
struct TelegramClaims {
    #[serde(default)]
    iss: String,
    #[serde(default)]
    aud: serde_json::Value,
    #[serde(default)]
    exp: i64,
    #[serde(default)]
    nbf: i64,
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    id: Option<serde_json::Value>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    preferred_username: Option<String>,
}

fn der_length(len: usize) -> Vec<u8> {
    if len < 0x80 {
        vec![len as u8]
    } else if len <= 0xff {
        vec![0x81, len as u8]
    } else {
        vec![0x82, ((len >> 8) & 0xff) as u8, (len & 0xff) as u8]
    }
}

fn der_tlv(tag: u8, value: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend(der_length(value.len()));
    out.extend(value);
    out
}

fn base64url_decode(raw: &str) -> Result<Vec<u8>, String> {
    URL_SAFE_NO_PAD
        .decode(raw.trim_end_matches('='))
        .map_err(|error| format!("invalid base64url: {error}"))
}

fn der_positive_int(raw: &[u8]) -> Vec<u8> {
    let trimmed = raw.iter().position(|byte| *byte != 0).unwrap_or(raw.len());
    let bytes = &raw[trimmed.min(raw.len())..];
    let mut out = Vec::with_capacity(bytes.len() + 1);
    if bytes.first().is_none_or(|byte| *byte >= 0x80) {
        out.push(0);
    }
    out.extend(bytes);
    der_tlv(0x02, &out)
}

/// PKCS#1 RSAPublicKey DER (RFC 8017), which `ring::signature::RSA_PKCS1_*`
/// expects when constructing an `UnparsedPublicKey`.
fn rsa_pkcs1_der(n: &[u8], e: &[u8]) -> Vec<u8> {
    let mut body = der_positive_int(n);
    body.extend(der_positive_int(e));
    der_tlv(0x30, &body)
}

fn ec_p256_spki_der(x: &[u8], y: &[u8]) -> Result<Vec<u8>, String> {
    if x.len() != 32 || y.len() != 32 {
        return Err("invalid P-256 JWK coordinates".to_string());
    }
    let mut point = Vec::with_capacity(65);
    point.push(0x04);
    point.extend(x);
    point.extend(y);
    // id-ecPublicKey (1.2.840.10045.2.1) + prime256v1 (1.2.840.10045.3.1.7)
    let mut body = vec![
        0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
        0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07,
    ];
    body.extend(der_tlv(0x03, &point));
    Ok(der_tlv(0x30, &body))
}

fn verify_jwt_signature(alg: &str, jwk: &Jwk, signing_input: &[u8], signature: &[u8]) -> Result<(), String> {
    match alg {
        "RS256" => {
            if jwk.kty != "RSA" {
                return Err("JWK key type mismatch".to_string());
            }
            let key = rsa_pkcs1_der(&base64url_decode(&jwk.n)?, &base64url_decode(&jwk.e)?);
            let public_key = ring::signature::UnparsedPublicKey::new(
                &ring::signature::RSA_PKCS1_2048_8192_SHA256,
                &key,
            );
            public_key
                .verify(signing_input, signature)
                .map_err(|_| "invalid RS256 signature".to_string())
        }
        "ES256" => {
            if jwk.kty != "EC" {
                return Err("JWK key type mismatch".to_string());
            }
            let key = ec_p256_spki_der(&base64url_decode(&jwk.x)?, &base64url_decode(&jwk.y)?)?;
            let public_key = ring::signature::UnparsedPublicKey::new(
                &ring::signature::ECDSA_P256_SHA256_ASN1,
                &key,
            );
            public_key
                .verify(signing_input, signature)
                .map_err(|_| "invalid ES256 signature".to_string())
        }
        other => Err(format!("unsupported JWT algorithm: {other}")),
    }
}

async fn verify_telegram_id_token(
    state: &AppState,
    config: &ProviderConfig,
    id_token: &str,
) -> Result<TelegramClaims, String> {
    let parts: Vec<&str> = id_token.split('.').collect();
    if parts.len() != 3 {
        return Err("malformed ID token".to_string());
    }
    let header: serde_json::Value = serde_json::from_slice(&base64url_decode(parts[0])?)
        .map_err(|error| format!("invalid JWT header: {error}"))?;
    let alg = header.get("alg").and_then(serde_json::Value::as_str).unwrap_or("");
    let kid = header.get("kid").and_then(serde_json::Value::as_str).unwrap_or("");
    let signature = base64url_decode(parts[2])?;

    let jwks_response = state
        .http
        .get(&config.jwks_endpoint)
        .send()
        .await
        .map_err(|error| format!("JWKS request failed: {error}"))?;
    if !jwks_response.status().is_success() {
        return Err(format!("JWKS endpoint returned {}", jwks_response.status()));
    }
    let jwks: Jwks = jwks_response
        .json()
        .await
        .map_err(|error| format!("invalid JWKS: {error}"))?;
    let jwk = jwks
        .keys
        .iter()
        .find(|key| key.kid == kid && (key.alg.is_empty() || key.alg == alg))
        .ok_or_else(|| "no matching JWK for ID token".to_string())?;
    verify_jwt_signature(alg, jwk, format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)?;

    let claims: TelegramClaims = serde_json::from_slice(&base64url_decode(parts[1])?)
        .map_err(|error| format!("invalid ID token claims: {error}"))?;
    let now = jiff::Timestamp::now().as_second();
    if claims.exp <= now {
        return Err("ID token has expired".to_string());
    }
    if claims.nbf > now + 60 {
        return Err("ID token is not yet valid".to_string());
    }
    if !config.issuer.is_empty() && claims.iss != config.issuer {
        return Err("ID token issuer mismatch".to_string());
    }
    let aud_ok = match &claims.aud {
        serde_json::Value::String(value) => value == &config.client_id,
        serde_json::Value::Array(values) => values.iter().any(|value| value.as_str() == Some(&config.client_id)),
        _ => false,
    };
    if !aud_ok {
        return Err("ID token audience mismatch".to_string());
    }
    Ok(claims)
}

fn sanitize_username(raw: &str, provider: OAuthProvider, fallback_id: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
        .take(14)
        .collect();
    let cleaned = cleaned.trim_matches('_');
    let prefix = provider.id();
    let base = if cleaned.len() >= 3 {
        format!("{prefix}_{cleaned}")
    } else {
        let digits: String = fallback_id.chars().filter(|ch| ch.is_ascii_digit()).take(10).collect();
        format!("{prefix}_{}", if digits.is_empty() { "user" } else { &digits })
    };
    let mut candidate: String = base.chars().take(22).collect();
    while candidate.len() < 3 {
        candidate.push('_');
    }
    candidate
}

pub async fn callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider): Path<String>,
    Query(params): Query<CallbackParams>,
) -> AppResult<Response> {
    let provider = parse_provider(&provider)?;
    let oauth_state = states().remove(&params.state).map(|entry| entry.1);
    let Some(oauth_state) = oauth_state.filter(|s| {
        s.created_at.elapsed() < STATE_TTL && s.provider == provider
    }) else {
        return Err(oauth_error("invalid or expired OAuth state"));
    };
    let sharecode = oauth_state.sharecode;
    if !params.error.is_empty() {
        return Ok(error_redirect(&headers, provider, &sharecode, "authorization_denied", ""));
    }
    let config = load_config(&state, provider).await.map_err(internal_error)?;
    if !config.enabled || config.client_id.is_empty() || config.client_secret.is_empty() {
        return Ok(error_redirect(&headers, provider, &sharecode, "not_configured", ""));
    }
    let code = params.code.trim();
    if code.is_empty() {
        return Ok(error_redirect(&headers, provider, &sharecode, "missing_code", ""));
    }

    let token = match exchange_code(
        &state,
        &config,
        &headers,
        code,
        oauth_state.code_verifier.as_deref(),
    )
    .await
    {
        Ok(token) => token,
        Err(detail) => {
            let code = if detail.contains("empty access token") || detail.contains("ID token") {
                "token_empty"
            } else {
                "token_exchange_failed"
            };
            return Ok(error_redirect(&headers, provider, &sharecode, code, &detail));
        }
    };
    if token.access_token.is_empty() && token.id_token.is_empty() {
        let detail = token
            .error_description
            .or(token.message)
            .unwrap_or_else(|| "empty token response".to_string());
        return Ok(error_redirect(&headers, provider, &sharecode, "token_empty", &detail));
    }
    let identity = match fetch_user_identity(&state, &config, &token).await {
        Ok(identity) => identity,
        Err(detail) => {
            let code = if detail.contains("trust level") {
                "trust_level_too_low"
            } else if detail.contains("identity") || detail.contains("JWKS") || detail.contains("ID token") {
                "invalid_user"
            } else {
                "userinfo_failed"
            };
            return Ok(error_redirect(&headers, provider, &sharecode, code, &detail));
        }
    };
    if let Some(min_trust_level) = identity.trust_level
        && min_trust_level < config.min_trust_level
    {
        return Ok(error_redirect(&headers, provider, &sharecode, "trust_level_too_low", ""));
    }
    let provider_user_id = identity.provider_user_id;

    let db = state.full_db();
    let user_store = &db.user_store;
    let settings_store = &db.settings_store;
    let session_ttl_days = settings_store
        .get_session_ttl_days()
        .await
        .map_err(internal_error)?;
    let tx = user_store.db.begin_write().await.map_err(internal_error)?;
    let binding = tx
        .query_one_raw(user_store.db.stmt(
            "SELECT user_id FROM user_oauth_bindings WHERE provider = $1 AND provider_user_id = $2",
            vec![provider.id().into(), provider_user_id.clone().into()],
        ))
        .await
        .map_err(internal_error)?;
    let user_id = match binding {
        Some(row) => row.try_get("", "user_id").map_err(internal_error)?,
        None => {
            let oauth_only = settings_store
                .get_oauth_only_registration()
                .await
                .map_err(internal_error)?;
            if !oauth_only {
                let registration_mode = settings_store
                    .get("registration_mode")
                    .await
                    .map_err(internal_error)?
                    .unwrap_or_else(|| "open".to_string());
                if registration_mode == "closed" {
                    return Ok(error_redirect(&headers, provider, &sharecode, "registration_disabled", ""));
                }
                if registration_mode == "invite" {
                    return Ok(error_redirect(&headers, provider, &sharecode, "invite_required", ""));
                }
            }
            let first = !user_store.has_registered_users(&*tx).await.map_err(internal_error)?;
            let role = if first { UserRole::SuperAdmin } else { UserRole::User };
            let random_password = random_url_token(24);
            let password_hash = crate::users::UserStore::hash_password_async(&random_password)
                .await
                .map_err(internal_error)?;
            let base = sanitize_username(&identity.username, provider, &provider_user_id);
            let mut user = None;
            for attempt in 0..8 {
                let candidate = if attempt == 0 {
                    base.clone()
                } else {
                    let suffix = format!("_{:02}", attempt);
                    let keep = 22 - suffix.len();
                    format!("{}{}", &base[..keep.min(base.len())], suffix)
                };
                if let Some(created) = user_store
                    .insert_user_tx(&tx, &candidate, password_hash.clone(), role, true, Vec::new())
                    .await
                    .map_err(internal_error)?
                {
                    user = Some(created);
                    break;
                }
            }
            let Some(user) = user else {
                return Ok(error_redirect(&headers, provider, &sharecode, "username_conflict", ""));
            };
            tx.execute_raw(user_store.db.stmt(
                "INSERT INTO user_oauth_bindings (provider, provider_user_id, user_id, created_at) VALUES ($1, $2, $3, $4)",
                vec![
                    provider.id().into(),
                    provider_user_id.clone().into(),
                    user.id.clone().into(),
                    jiff::Timestamp::now().to_string().into(),
                ],
            ))
            .await
            .map_err(internal_error)?;
            if first {
                tx.execute_raw(user_store.db.stmt(
                    "UPDATE users SET balance_unlimited = 1 WHERE id = $1",
                    vec![user.id.clone().into()],
                ))
                .await
                .map_err(internal_error)?;
            }
            user.id
        }
    };
    let enabled = tx
        .query_one_raw(user_store.db.stmt(
            "SELECT enabled FROM users WHERE id = $1",
            vec![user_id.clone().into()],
        ))
        .await
        .map_err(internal_error)?
        .ok_or_else(|| oauth_error("bound user no longer exists"))?
        .try_get::<i32>("", "enabled")
        .map_err(internal_error)?;
    if enabled == 0 {
        return Ok(error_redirect(&headers, provider, &sharecode, "account_disabled", ""));
    }
    let session = user_store
        .insert_session(&*tx, &user_id, session_ttl_days)
        .await
        .map_err(internal_error)?;
    tx.commit().await.map_err(internal_error)?;
    user_store.update_last_login(&user_id).await.ok();

    let cookie = super::auth::build_session_cookie(&session.token, session_ttl_days);
    let mut response = callback_redirect(
        &headers,
        provider,
        &sharecode,
        &format!("oauth_session={}", session.token),
    );
    response.headers_mut().insert(header::SET_COOKIE, cookie.parse().map_err(internal_error)?);
    response.headers_mut().insert(header::CACHE_CONTROL, "no-store".parse().map_err(internal_error)?);
    Ok(response)
}

fn percent_encode(raw: &str) -> String {
    raw.chars()
        .take(120)
        .flat_map(|ch| {
            let mut bytes = [0u8; 4];
            ch.encode_utf8(&mut bytes)
                .bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_parse_and_ids() {
        for provider in OAuthProvider::ALL {
            assert_eq!(OAuthProvider::parse(provider.id()), Some(provider));
        }
        assert_eq!(OAuthProvider::parse("unknown"), None);
    }

    #[test]
    fn pkce_s256_matches_rfc7636_vector() {
        assert_eq!(
            pkce_s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn rsa_pkcs1_der_encodes_sequence_length() {
        let der = rsa_pkcs1_der(&[0x80, 0x01, 0x02], &[0x01, 0x00, 0x01]);
        assert_eq!(der[0], 0x30);
        assert_eq!(der[1] as usize, der.len() - 2);
        assert_eq!(der.len(), 13);
    }
}
