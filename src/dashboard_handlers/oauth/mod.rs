mod accounts;
mod flows;
mod providers;

use super::extract::Json;
use super::session_helpers::{extract_session_token, get_current_user};
use crate::app::AppState;
use crate::settings::oauth::{Provider, ProviderConfig};
use crate::users::store::identities::Identity;
pub(super) use accounts::{
    clear_proof, ensure_login_method, password_or_verified, registration_identity,
};
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post};
pub(crate) use flows::Flows;
use flows::{Action, Binding, Proof, Started};
use monoize_core::error::{AppError, AppResult};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/{provider}/start", post(start))
        .route("/{provider}/callback", get(callback))
        .route("/pending", get(accounts::pending))
        .route("/finish", post(accounts::finish))
        .route("/link", post(accounts::link))
        .route("/identities", get(accounts::identities))
        .route("/identities/{provider}", delete(accounts::unlink))
}

#[derive(Clone, Copy)]
enum Failure {
    Config,
    Expired,
    Provider,
    Identity,
    Trust,
    Denied,
    Different,
    Linked,
}

impl Failure {
    fn code(self) -> &'static str {
        match self {
            Self::Config => "oauth_config",
            Self::Expired => "oauth_expired",
            Self::Provider => "oauth_provider",
            Self::Identity => "oauth_identity",
            Self::Trust => "oauth_trust",
            Self::Denied => "oauth_cancelled",
            Self::Different => "oauth_different",
            Self::Linked => "oauth_linked",
        }
    }
}

impl From<Failure> for AppError {
    fn from(f: Failure) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            f.code(),
            "could not complete external sign-in",
        )
    }
}

fn internal(_: impl std::fmt::Display) -> AppError {
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        "could not load sign-in data",
    )
}

struct Config {
    provider: ProviderConfig,
    callback: String,
    origin: String,
    stamp: [u8; 32],
}

impl Config {
    async fn load(state: &AppState, id: Provider) -> Result<Self, Failure> {
        let settings = &state.full_db().settings_store;
        let provider = settings
            .oauth_settings()
            .await
            .map_err(|_| Failure::Config)?
            .enabled(id)
            .cloned()
            .ok_or(Failure::Config)?;
        let origin = settings
            .get("site_public_origin")
            .await
            .map_err(|_| Failure::Config)?
            .filter(|s| !s.is_empty())
            .ok_or(Failure::Config)?;
        let callback = format!("{origin}/api/dashboard/auth/oauth/{}/callback", id.id());
        let stamp = Sha256::digest(
            serde_json::to_vec(&(&callback, &provider)).map_err(|_| Failure::Config)?,
        )
        .into();
        Ok(Self {
            provider,
            callback,
            origin,
            stamp,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    action: Action,
    #[serde(default)]
    invite: String,
    #[serde(default)]
    captcha_token: String,
}

async fn start(
    State(state): State<AppState>,
    Path(id): Path<Provider>,
    headers: HeaderMap,
    Json(body): Json<Start>,
) -> AppResult<Response> {
    let config = Config::load(&state, id).await?;
    let origin = reqwest::Url::parse(&config.origin)
        .map_err(|_| Failure::Config)?
        .origin()
        .ascii_serialization();
    if headers.get(header::ORIGIN).and_then(|h| h.to_str().ok()) != Some(origin.as_str()) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "oauth_origin_mismatch",
            "open the configured dashboard address to sign in",
        ));
    }
    let binding = match body.action {
        Action::Login => {
            super::auth::verify_captcha(&state, &body.captcha_token).await?;
            None
        }
        Action::Link | Action::Verify => {
            let user = get_current_user(&headers, &state).await?;
            Some(Binding::new(&headers, user.id)?)
        }
    };
    let csrf = flows::random();
    let authorization = providers::authorize(
        &state,
        id,
        &config.provider,
        &config.callback,
        &csrf,
        body.action == Action::Verify,
    )
    .await?;
    let url = authorization.url.to_string();
    let flow = Started {
        provider: id,
        action: body.action,
        binding,
        csrf,
        authorization,
        stamp: config.stamp,
        invite: body.invite.chars().take(128).collect(),
    };
    let cookie = state.oauth_flows.start(flow, &config.origin)?;
    Ok((
        [
            (header::SET_COOKIE, cookie),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        Json(json!({"url":url})),
    )
        .into_response())
}

#[derive(Deserialize)]
struct Callback {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
    iss: Option<String>,
}

async fn callback(
    State(state): State<AppState>,
    Path(id): Path<Provider>,
    headers: HeaderMap,
    Query(query): Query<Callback>,
) -> Response {
    let started = state.oauth_flows.take(&headers, id, query.state.as_deref());
    let settings = started.as_ref().is_ok_and(|f| f.action != Action::Login);
    let mut response = match complete(&state, started, query).await {
        Ok((url, cookie)) => ([(header::SET_COOKIE, cookie)], Redirect::to(url)).into_response(),
        Err(failure) => {
            let path = if settings { "/settings" } else { "/login" };
            Redirect::to(&format!("{path}?oauth_error={}", failure.code())).into_response()
        }
    };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    response
}

async fn complete(
    state: &AppState,
    flow: Result<Started, Failure>,
    query: Callback,
) -> Result<(&'static str, String), Failure> {
    let flow = flow?;
    if query.error.is_some() {
        return Err(Failure::Denied);
    }
    let code = query
        .code
        .filter(|s| !s.is_empty())
        .ok_or(Failure::Denied)?;
    let config = Config::load(state, flow.provider).await?;
    if config.stamp != flow.stamp
        || query
            .iss
            .is_some_and(|s| s != flow.provider.issuer(&config.provider))
    {
        return Err(Failure::Expired);
    }
    let identity = providers::exchange(
        state,
        flow.provider,
        &config.provider,
        flow.authorization,
        &config.callback,
        &code,
    )
    .await?;
    let owner = state
        .full_db()
        .user_store
        .identity_owner(&identity)
        .await
        .map_err(|_| Failure::Identity)?;
    let url = match flow.action {
        Action::Login if owner.is_some() => "/login?oauth=signin",
        Action::Login => "/login?oauth=join",
        Action::Link if owner.is_none() => "/settings?oauth=confirm",
        Action::Link => return Err(Failure::Linked),
        Action::Verify
            if flow
                .binding
                .as_ref()
                .is_some_and(|b| Some(&b.uid) == owner.as_ref()) =>
        {
            "/settings?oauth=verified"
        }
        Action::Verify => return Err(Failure::Different),
    };
    let proof = Proof {
        identity,
        binding: flow.binding,
        action: flow.action,
        stamp: flow.stamp,
        invite: flow.invite,
        owner,
    };
    Ok((url, state.oauth_flows.save(proof, &config.origin)?))
}
