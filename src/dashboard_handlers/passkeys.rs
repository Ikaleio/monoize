use super::auth::{self, lock_account};
use super::extract::Json;
use super::session_helpers::{extract_session_token, get_current_user};
use crate::app::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use monoize_core::error::{AppError, AppResult};
use sea_orm::{ConnectionTrait, FromQueryResult};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use webauthn_rs::prelude::*;

const LIFETIME: Duration = Duration::from_secs(180);
const MAX_PENDING: usize = 4096;

fn internal(error: impl std::fmt::Display) -> AppError {
    tracing::error!(%error, "passkey operation failed");
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        "passkey operation failed",
    )
}

fn invalid() -> AppError {
    AppError::new(
        StatusCode::BAD_REQUEST,
        "passkey_invalid",
        "passkey verification failed",
    )
}

fn unavailable() -> AppError {
    AppError::new(
        StatusCode::BAD_REQUEST,
        "passkey_origin",
        "invalid passkey origin",
    )
}

fn private(body: impl Serialize) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

struct Site {
    origin: Url,
    rp_id: String,
    webauthn: Webauthn,
}

impl Site {
    fn from_request(headers: &HeaderMap, uri: &Uri) -> AppResult<Self> {
        let authority = uri
            .authority()
            .map(|a| a.as_str())
            .or_else(|| headers.get(header::HOST)?.to_str().ok())
            .ok_or_else(unavailable)?;
        let raw = headers
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(unavailable)?;
        let origin = Url::parse(raw).map_err(|_| unavailable())?;
        let rp_id = origin.domain().ok_or_else(unavailable)?;
        // The browser's origin must match the public Host, not an arbitrary forwarded header.
        if !raw.eq_ignore_ascii_case(&format!("{}://{authority}", origin.scheme()))
            || origin.origin().ascii_serialization() != raw
            || !(origin.scheme() == "https" || (origin.scheme() == "http" && rp_id == "localhost"))
        {
            return Err(unavailable());
        }
        let webauthn = WebauthnBuilder::new(rp_id, &origin)
            .map_err(|_| unavailable())?
            .rp_name("Monoize")
            .timeout(LIFETIME)
            .build()
            .map_err(internal)?;
        Ok(Self {
            rp_id: rp_id.to_owned(),
            origin,
            webauthn,
        })
    }
}

enum Ceremony {
    Register {
        state: PasskeyRegistration,
        user_id: String,
        binding: [u8; 32],
        name: String,
    },
    Login(DiscoverableAuthentication),
}

struct Pending {
    expires: Instant,
    origin: Url,
    ceremony: Ceremony,
}

// Only the primary serves the dashboard. Keep verification state server-side and single-use.
#[derive(Default)]
pub(crate) struct Challenges(Mutex<HashMap<Uuid, Pending>>);

impl Challenges {
    fn start(
        &self,
        origin: Url,
        ceremony: Ceremony,
        options: impl Serialize,
    ) -> AppResult<Response> {
        let ticket = Uuid::new_v4();
        let now = Instant::now();
        let mut pending = self.0.lock().map_err(internal)?;
        if pending.len() >= MAX_PENDING {
            pending.retain(|_, item| item.expires > now);
            if pending.len() >= MAX_PENDING {
                return Err(AppError::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "passkey_busy",
                    "too many pending challenges",
                ));
            }
        }
        pending.insert(
            ticket,
            Pending {
                expires: now + LIFETIME,
                origin,
                ceremony,
            },
        );
        drop(pending);
        Ok(private(json!({ "ticket": ticket, "options": options })))
    }

    fn take(&self, ticket: Uuid, origin: &Url) -> AppResult<Ceremony> {
        self.0
            .lock()
            .map_err(internal)?
            .remove(&ticket)
            .filter(|item| item.expires > Instant::now() && &item.origin == origin)
            .map(|item| item.ceremony)
            .ok_or_else(invalid)
    }
}

fn registration_binding(headers: &HeaderMap, password_hash: &str) -> AppResult<[u8; 32]> {
    let token = extract_session_token(headers).ok_or_else(invalid)?;
    Ok(Sha256::new()
        .chain_update(password_hash)
        .chain_update(token)
        .finalize()
        .into())
}

fn name(value: &str) -> AppResult<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 64 || value.chars().any(char::is_control) {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "passkey_name",
            "invalid passkey name",
        )
        .with_param("name"));
    }
    Ok(value.to_owned())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Registration {
    name: String,
    password: String,
}

pub(crate) async fn start_registration(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Json(body): Json<Registration>,
) -> AppResult<Response> {
    let site = Site::from_request(&headers, &uri)?;
    let user = get_current_user(&headers, &state).await?;
    let name = name(&body.name)?;
    if !super::oauth::password_or_verified(&state, &headers, &user, &body.password).await? {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_current_password",
            "current password is incorrect",
        )
        .with_param("password"));
    }
    let db = &state.full_db().user_store.db;
    let excluded = db
        .read()
        .query_all_raw(db.stmt(
            "SELECT credential_id FROM user_passkeys WHERE user_id = $1 AND rp_id = $2",
            vec![user.id.clone().into(), site.rp_id.into()],
        ))
        .await
        .map_err(internal)?
        .into_iter()
        .map(|row| {
            let id: String = row.try_get("", "credential_id").map_err(internal)?;
            URL_SAFE_NO_PAD.decode(id).map_err(internal)
        })
        .collect::<AppResult<Vec<_>>>()?;
    let (options, registration) = site
        .webauthn
        .start_passkey_registration(
            Uuid::parse_str(&user.id).map_err(internal)?,
            &user.username,
            &user.username,
            Some(excluded),
        )
        .map_err(internal)?;
    let mut options = serde_json::to_value(options.public_key).map_err(internal)?;
    // Username-free login needs a discoverable credential, even on roaming authenticators.
    options["authenticatorSelection"]["residentKey"] = json!("required");
    options["authenticatorSelection"]["requireResidentKey"] = json!(true);
    state.passkey_challenges.start(
        site.origin,
        Ceremony::Register {
            state: registration,
            user_id: user.id,
            binding: registration_binding(&headers, &user.password_hash)?,
            name,
        },
        options,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Finish<T> {
    ticket: Uuid,
    credential: T,
}

#[derive(Serialize, FromQueryResult)]
pub(crate) struct Summary {
    id: String,
    name: String,
    rp_id: String,
}

pub(crate) async fn finish_registration(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Json(body): Json<Finish<RegisterPublicKeyCredential>>,
) -> AppResult<Response> {
    let site = Site::from_request(&headers, &uri)?;
    let current = get_current_user(&headers, &state).await?;
    let Ceremony::Register {
        state: registration,
        user_id,
        binding,
        name,
    } = state.passkey_challenges.take(body.ticket, &site.origin)?
    else {
        return Err(invalid());
    };
    if current.id != user_id || binding != registration_binding(&headers, &current.password_hash)? {
        return Err(invalid());
    }
    let key = site
        .webauthn
        .finish_passkey_registration(&body.credential, &registration)
        .map_err(|_| invalid())?;
    let row = Summary {
        id: Uuid::new_v4().to_string(),
        name,
        rp_id: site.rp_id,
    };
    let store = &state.full_db().user_store;
    let (tx, user) = lock_account(store, &user_id).await?;
    if !user.enabled || user.password_hash != current.password_hash {
        return Err(invalid());
    }
    let inserted = tx.execute_raw(store.db.stmt(
        "INSERT INTO user_passkeys (id, user_id, rp_id, credential_id, credential, name, created_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT (rp_id, credential_id) DO NOTHING",
        vec![row.id.clone().into(), user_id.into(), row.rp_id.clone().into(), URL_SAFE_NO_PAD.encode(key.cred_id()).into(),
             serde_json::to_string(&key).map_err(internal)?.into(), row.name.clone().into(), jiff::Timestamp::now().as_millisecond().into()],
    )).await.map_err(internal)?;
    if inserted.rows_affected() != 1 {
        return Err(AppError::new(
            StatusCode::CONFLICT,
            "passkey_exists",
            "passkey already registered",
        ));
    }
    tx.commit().await.map_err(internal)?;
    Ok(private(row))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Login {
    #[serde(default)]
    captcha_token: String,
}

pub(crate) async fn start_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Json(body): Json<Login>,
) -> AppResult<Response> {
    let site = Site::from_request(&headers, &uri)?;
    auth::verify_captcha(&state, &body.captcha_token).await?;
    let (options, login) = site
        .webauthn
        .start_discoverable_authentication()
        .map_err(internal)?;
    state
        .passkey_challenges
        .start(site.origin, Ceremony::Login(login), options.public_key)
}

pub(crate) async fn finish_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    Json(body): Json<Finish<PublicKeyCredential>>,
) -> AppResult<Response> {
    let site = Site::from_request(&headers, &uri)?;
    let Ceremony::Login(login) = state.passkey_challenges.take(body.ticket, &site.origin)? else {
        return Err(invalid());
    };
    let (user_id, credential_id) = site
        .webauthn
        .identify_discoverable_authentication(&body.credential)
        .map_err(|_| invalid())?;
    let db = state.full_db();
    let store = &db.user_store;
    let uid = user_id.to_string();
    let row = store.db.read().query_one_raw(store.db.stmt(
        "SELECT id, credential FROM user_passkeys WHERE user_id = $1 AND rp_id = $2 AND credential_id = $3",
        vec![uid.clone().into(), site.rp_id.into(), URL_SAFE_NO_PAD.encode(credential_id).into()],
    )).await.map_err(internal)?.ok_or_else(invalid)?;
    let id: String = row.try_get("", "id").map_err(internal)?;
    let stored: String = row.try_get("", "credential").map_err(internal)?;
    let mut key: Passkey = serde_json::from_str(&stored).map_err(internal)?;
    let result = site
        .webauthn
        .finish_discoverable_authentication_v2(&body.credential, login, &key)
        .map_err(|_| invalid())?;
    if !result.user_verified() {
        return Err(invalid());
    }
    let changed = key.update_credential(&result).ok_or_else(invalid)?;
    let session_settings = db
        .settings_store
        .session_settings()
        .await
        .map_err(internal)?;
    let (tx, user) = lock_account(store, &uid).await?;
    if !user.enabled {
        return Err(invalid());
    }
    // Verify outside the write lock, then reject credentials deleted or advanced in the meantime.
    let current = tx.query_one_raw(store.db.stmt(
        "SELECT EXISTS(SELECT 1 FROM user_two_factor WHERE user_id = $1 AND last_step IS NOT NULL) AS protected
         FROM user_passkeys WHERE id = $2 AND user_id = $1 AND credential = $3",
        vec![uid.into(), id.clone().into(), stored.into()],
    )).await.map_err(internal)?.ok_or_else(invalid)?;
    let protected: bool = current.try_get("", "protected").map_err(internal)?;
    if changed {
        tx.execute_raw(store.db.stmt(
            "UPDATE user_passkeys SET credential = $2 WHERE id = $1",
            vec![
                id.into(),
                serde_json::to_string(&key).map_err(internal)?.into(),
            ],
        ))
        .await
        .map_err(internal)?;
    }
    auth::finish_login(store, tx, user, session_settings, protected).await
}

pub(crate) async fn list(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    let user = get_current_user(&headers, &state).await?;
    let db = &state.full_db().user_store.db;
    let keys = Summary::find_by_statement(db.stmt(
        "SELECT id, name, rp_id FROM user_passkeys WHERE user_id = $1 ORDER BY created_at, id",
        vec![user.id.into()],
    ))
    .all(db.read())
    .await
    .map_err(internal)?;
    Ok(private(keys))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rename {
    name: String,
}

fn modified(count: u64) -> AppResult<Response> {
    if count == 0 {
        return Err(AppError::new(
            StatusCode::NOT_FOUND,
            "passkey_missing",
            "passkey not found",
        ));
    }
    Ok(private(json!({"success":true})))
}

pub(crate) async fn rename(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Rename>,
) -> AppResult<Response> {
    let user = get_current_user(&headers, &state).await?;
    let db = &state.full_db().user_store.db;
    let result = db
        .write()
        .await
        .execute_raw(db.stmt(
            "UPDATE user_passkeys SET name = $3 WHERE id = $1 AND user_id = $2",
            vec![id.into(), user.id.into(), name(&body.name)?.into()],
        ))
        .await
        .map_err(internal)?;
    modified(result.rows_affected())
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let user = get_current_user(&headers, &state).await?;
    let db = state.full_db();
    let methods = db.settings_store.oauth_settings().await.map_err(internal)?;
    let (tx, current) = lock_account(&db.user_store, &user.id).await?;
    let result = tx
        .execute_raw(db.user_store.db.stmt(
            "DELETE FROM user_passkeys WHERE id = $1 AND user_id = $2",
            vec![id.into(), user.id.into()],
        ))
        .await
        .map_err(internal)?;
    super::oauth::ensure_login_method(&db.user_store, &*tx, &current, &methods).await?;
    tx.commit().await.map_err(internal)?;
    modified(result.rows_affected())
}
