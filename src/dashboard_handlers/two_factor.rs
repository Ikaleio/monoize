mod secret;

use super::auth::{finish_login, lock_account};
use super::extract::Json;
use super::session_helpers::{extract_session_token, get_current_user};
use crate::app::AppState;
use crate::db::WriteTransaction;
use crate::users::{User, UserStore};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use jiff::Timestamp;
use monoize_core::error::{AppError, AppResult};
use sea_orm::{ConnectionTrait, FromQueryResult};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;

const TTL: i64 = 300;
const MAX_FAILURES: i32 = 5;

fn internal(error: impl std::fmt::Display) -> AppError {
    tracing::error!(%error, "two-factor operation failed");
    AppError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        "two-factor operation failed",
    )
}

fn expired() -> AppError {
    AppError::new(
        StatusCode::CONFLICT,
        "two_factor_expired",
        "verification expired or account changed; start again",
    )
}

fn locked() -> AppError {
    AppError::new(
        StatusCode::TOO_MANY_REQUESTS,
        "two_factor_locked",
        "too many attempts; try again in five minutes",
    )
}

fn private(body: serde_json::Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

pub(super) async fn enabled_users(store: &UserStore, users: &[User]) -> AppResult<HashSet<String>> {
    let mut values = Vec::new();
    let filter = crate::users::store::user_page_filter(users, &mut values);
    store
        .db
        .read()
        .query_all_raw(store.db.stmt(
            &format!("SELECT user_id FROM user_two_factor WHERE last_step IS NOT NULL{filter}"),
            values,
        ))
        .await
        .map_err(internal)?
        .into_iter()
        .map(|row| row.try_get("", "user_id").map_err(internal))
        .collect()
}

#[derive(FromQueryResult)]
struct Factor {
    totp_secret: String,
    // NULL until the first authenticator code confirms enrollment.
    last_step: Option<i64>,
    recovery_hashes: String,
    proof_hash: String,
    expires_at: i64,
    failures: i32,
    retry_at: i64,
}

async fn lock_user(
    store: &UserStore,
    id: &str,
) -> AppResult<(WriteTransaction, User, Option<Factor>)> {
    let (tx, user) = lock_account(store, id).await?;
    let factor = Factor::find_by_statement(store.db.stmt(
        "SELECT * FROM user_two_factor WHERE user_id = $1",
        vec![id.into()],
    ))
    .one(&*tx)
    .await
    .map_err(internal)?;
    Ok((tx, user, factor))
}

fn proof(user: &User, ticket: &str) -> String {
    secret::digest(&format!("{}:{ticket}", user.password_hash))
}

impl Factor {
    fn check_ticket(&self, user: &User, ticket: &str) -> AppResult<()> {
        if !user.enabled
            || self.expires_at <= Timestamp::now().as_second()
            || self.proof_hash != proof(user, ticket)
        {
            return Err(expired());
        }
        Ok(())
    }

    async fn verify(
        &mut self,
        store: &UserStore,
        tx: WriteTransaction,
        user: &User,
        code: &str,
        allow_recovery: bool,
    ) -> AppResult<WriteTransaction> {
        let now = Timestamp::now().as_second();
        if self.retry_at > now {
            return Err(locked());
        }
        let code = code.trim();
        if let Some(step) = secret::matching_step(&self.totp_secret, code, now)? {
            if self.last_step.is_some_and(|last| step <= last) {
                return Err(AppError::new(
                    StatusCode::BAD_REQUEST,
                    "two_factor_reused",
                    "wait for a new authenticator code",
                ));
            }
            self.last_step = Some(step);
            return Ok(tx);
        }
        if allow_recovery && code.len() <= 64 {
            let hash = secret::recovery_hash(code);
            let mut hashes: Vec<String> =
                serde_json::from_str(&self.recovery_hashes).map_err(internal)?;
            if let Some(index) = hashes.iter().position(|h| h == &hash) {
                hashes.swap_remove(index);
                self.recovery_hashes = serde_json::to_string(&hashes).map_err(internal)?;
                return Ok(tx);
            }
        }
        let blocked = self.failures + 1 >= MAX_FAILURES;
        tx.execute_raw(store.db.stmt(
            "UPDATE user_two_factor SET failures = $2, retry_at = $3 WHERE user_id = $1",
            vec![
                user.id.clone().into(),
                (if blocked { 0 } else { self.failures + 1 }).into(),
                (if blocked { now + TTL } else { 0 }).into(),
            ],
        ))
        .await
        .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        Err(if blocked {
            locked()
        } else {
            AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_two_factor",
                "invalid verification code",
            )
        })
    }

    async fn save_verified(
        &self,
        store: &UserStore,
        tx: &WriteTransaction,
        id: &str,
    ) -> AppResult<()> {
        tx.execute_raw(store.db.stmt(
            "UPDATE user_two_factor SET last_step = $2, recovery_hashes = $3,
             proof_hash = '', expires_at = 0, failures = 0, retry_at = 0 WHERE user_id = $1",
            vec![
                id.into(),
                self.last_step.into(),
                self.recovery_hashes.clone().into(),
            ],
        ))
        .await
        .map_err(internal)?;
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Setup {
    password: String,
}

pub(crate) async fn setup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Setup>,
) -> AppResult<Response> {
    let current = get_current_user(&headers, &state).await?;
    let token = extract_session_token(&headers).ok_or_else(expired)?;
    if !super::oauth::password_or_verified(&state, &headers, &current, &body.password).await? {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "invalid_current_password",
            "current password is incorrect",
        ));
    }
    let store = &state.full_db().user_store;
    let (tx, user, factor) = lock_user(store, &current.id).await?;
    if !user.enabled
        || user.password_hash != current.password_hash
        || factor.is_some_and(|f| f.last_step.is_some())
    {
        return Err(expired());
    }
    let secret = secret::generate()?;
    tx.execute_raw(store.db.stmt(
        "INSERT INTO user_two_factor (user_id, totp_secret, proof_hash, expires_at) VALUES ($1,$2,$3,$4)
         ON CONFLICT (user_id) DO UPDATE SET totp_secret = excluded.totp_secret,
         proof_hash = excluded.proof_hash, expires_at = excluded.expires_at, failures = 0, retry_at = 0",
        vec![
            user.id.clone().into(),
            secret.clone().into(),
            proof(&user, &token).into(),
            (Timestamp::now().as_second() + TTL).into(),
        ],
    ))
    .await
    .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    let account =
        percent_encoding::utf8_percent_encode(&user.username, percent_encoding::NON_ALPHANUMERIC);
    Ok(private(
        json!({"secret": secret, "uri": format!("otpauth://totp/Monoize:{account}?secret={secret}&issuer=Monoize&algorithm=SHA1&digits=6&period=30")}),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Confirm,
    Regenerate,
    Disable,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manage {
    action: Action,
    code: String,
}

pub(crate) async fn manage(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Manage>,
) -> AppResult<Response> {
    let current = get_current_user(&headers, &state).await?;
    let store = &state.full_db().user_store;
    let (tx, user, factor) = lock_user(store, &current.id).await?;
    let mut factor = factor.ok_or_else(expired)?;
    if !user.enabled || user.password_hash != current.password_hash {
        return Err(expired());
    }
    match (&body.action, factor.last_step) {
        (Action::Confirm, None) => {
            factor.check_ticket(&user, &extract_session_token(&headers).ok_or_else(expired)?)?
        }
        (Action::Regenerate | Action::Disable, Some(_)) => (),
        _ => return Err(expired()),
    }
    let tx = factor.verify(store, tx, &user, &body.code, false).await?;
    if matches!(body.action, Action::Disable) {
        return remove(store, tx, &user.id).await;
    }
    let codes = secret::recovery_codes();
    factor.recovery_hashes = serde_json::to_string(
        &codes
            .iter()
            .map(|c| secret::recovery_hash(c))
            .collect::<Vec<_>>(),
    )
    .map_err(internal)?;
    factor.save_verified(store, &tx, &user.id).await?;
    tx.commit().await.map_err(internal)?;
    Ok(private(json!({"recovery_codes": codes})))
}

async fn remove(store: &UserStore, tx: WriteTransaction, id: &str) -> AppResult<Response> {
    tx.execute_raw(store.db.stmt(
        "DELETE FROM user_two_factor WHERE user_id = $1",
        vec![id.into()],
    ))
    .await
    .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(private(json!({"success":true})))
}

pub(super) async fn primary_verified(
    state: &AppState,
    verified: User,
    identity: Option<&crate::users::store::identities::Identity>,
) -> AppResult<Response> {
    let db = state.full_db();
    let store = &db.user_store;
    let session_settings = db
        .settings_store
        .session_settings()
        .await
        .map_err(internal)?;
    let (tx, user, factor) = lock_user(store, &verified.id).await?;
    if !user.enabled || user.password_hash != verified.password_hash {
        return Err(expired());
    }
    if let Some(id) = identity
        && !store
            .identities(&*tx, &user.id)
            .await
            .map_err(internal)?
            .iter()
            .any(|link| {
                link.provider == id.provider
                    && link.issuer == id.issuer
                    && link.subject == id.subject
            })
    {
        return Err(expired());
    }
    if let Some(factor) = factor.filter(|f| f.last_step.is_some()) {
        let now = Timestamp::now().as_second();
        if factor.retry_at > now {
            return Err(locked());
        }
        let challenge = format!("{}.{}", user.id, hex::encode(secret::random::<32>()));
        tx.execute_raw(store.db.stmt(
            "UPDATE user_two_factor SET proof_hash = $2, expires_at = $3 WHERE user_id = $1",
            vec![
                user.id.clone().into(),
                proof(&user, &challenge).into(),
                (now + TTL).into(),
            ],
        ))
        .await
        .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        return Ok(private(
            json!({"two_factor_required":true, "challenge":challenge}),
        ));
    }
    finish_login(store, tx, user, session_settings, false).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Login {
    challenge: String,
    code: String,
}

pub(crate) async fn login(
    State(state): State<AppState>,
    Json(body): Json<Login>,
) -> AppResult<Response> {
    let (id, nonce) = body.challenge.split_once('.').ok_or_else(expired)?;
    if id.is_empty() || id.len() > 128 || nonce.len() != 64 || body.code.len() > 64 {
        return Err(expired());
    }
    let db = state.full_db();
    let store = &db.user_store;
    let session_settings = db
        .settings_store
        .session_settings()
        .await
        .map_err(internal)?;
    let (tx, user, factor) = lock_user(store, id).await?;
    let mut factor = factor
        .filter(|f| f.last_step.is_some())
        .ok_or_else(expired)?;
    factor.check_ticket(&user, &body.challenge)?;
    let tx = factor.verify(store, tx, &user, &body.code, true).await?;
    factor.save_verified(store, &tx, id).await?;
    finish_login(store, tx, user, session_settings, true).await
}
