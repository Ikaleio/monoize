use super::*;
use crate::dashboard_handlers::{auth::lock_account, two_factor};
use crate::users::{User, UserStore};
use sea_orm::ConnectionTrait;

fn private(value: serde_json::Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

pub(in crate::dashboard_handlers) fn clear_proof(state: &AppState, headers: &HeaderMap) {
    let _ = state.oauth_flows.remove(headers);
}

pub(in crate::dashboard_handlers) async fn registration_identity(
    state: &AppState,
    headers: &HeaderMap,
) -> AppResult<Identity> {
    let proof = Flows::proof(state, headers).await?;
    if proof.action != Action::Login || proof.owner.is_some() {
        return Err(Failure::Expired.into());
    }
    Ok(proof.identity)
}

pub(super) async fn pending(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let proof = Flows::proof(&state, &headers).await?;
    if proof.owner.is_some() {
        return Err(Failure::Expired.into());
    }
    if let Some(binding) = &proof.binding {
        let user = get_current_user(&headers, &state).await?;
        if !binding.matches(&headers, &user.id) {
            return Err(Failure::Different.into());
        }
    }
    let suggested: String = proof
        .identity
        .display_name
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
        .take(22)
        .collect();
    Ok(private(
        json!({"identity":proof.identity,"invite":proof.invite,"suggested":suggested}),
    ))
}

pub(super) async fn finish(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let proof = Flows::proof(&state, &headers).await?;
    if proof.action != Action::Login {
        return Err(Failure::Expired.into());
    }
    let id = proof.owner.ok_or(Failure::Expired)?;
    state.oauth_flows.remove(&headers)?;
    let store = &state.full_db().user_store;
    let user = store
        .get_user_by_id(&id)
        .await
        .map_err(internal)?
        .ok_or(Failure::Expired)?;
    if !user.enabled {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "account_disabled",
            "account is disabled",
        ));
    }
    two_factor::primary_verified(&state, user, Some(&proof.identity)).await
}

pub(super) async fn link(State(state): State<AppState>, headers: HeaderMap) -> AppResult<Response> {
    let proof = Flows::proof(&state, &headers).await?;
    let user = get_current_user(&headers, &state).await?;
    if proof.owner.is_some()
        || proof.action == Action::Verify
        || proof
            .binding
            .as_ref()
            .is_some_and(|b| !b.matches(&headers, &user.id))
    {
        return Err(Failure::Different.into());
    }
    let store = &state.full_db().user_store;
    let (tx, current) = lock_account(store, &user.id).await?;
    if !current.enabled
        || !store
            .attach_identity(&tx, &user.id, &proof.identity)
            .await
            .map_err(internal)?
    {
        return Err(Failure::Linked.into());
    }
    state.oauth_flows.remove(&headers)?;
    tx.commit().await.map_err(internal)?;
    Ok(private(json!({"success":true})))
}

async fn verified(state: &AppState, headers: &HeaderMap, user: &User) -> AppResult<bool> {
    let Ok(proof) = Flows::proof(state, headers).await else {
        return Ok(false);
    };
    if proof.action != Action::Verify
        || !proof
            .binding
            .as_ref()
            .is_some_and(|b| b.matches(headers, &user.id))
    {
        return Ok(false);
    }
    Ok(state
        .full_db()
        .user_store
        .identity_owner(&proof.identity)
        .await
        .map_err(internal)?
        .as_ref()
        == Some(&user.id))
}

pub(in crate::dashboard_handlers) async fn password_or_verified(
    state: &AppState,
    headers: &HeaderMap,
    user: &User,
    password: &str,
) -> AppResult<bool> {
    if !user.password_hash.is_empty() {
        return UserStore::verify_password_async(password, &user.password_hash)
            .await
            .map_err(internal);
    }
    if !verified(state, headers, user).await? {
        return Err(Failure::Expired.into());
    }
    Ok(true)
}

pub(super) async fn identities(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let user = get_current_user(&headers, &state).await?;
    let store = &state.full_db().user_store;
    let methods = state
        .full_db()
        .settings_store
        .oauth_settings()
        .await
        .map_err(internal)?;
    let links = store
        .identities(store.db.read(), &user.id)
        .await
        .map_err(internal)?;
    let linked = links
        .iter()
        .map(|link| json!({"identity":link,"enabled":link.enabled(&methods)}))
        .collect::<Vec<_>>();
    let confirmed = user.password_hash.is_empty() && verified(&state, &headers, &user).await?;
    Ok(private(
        json!({"linked":linked,"verified":confirmed,"has_password":!user.password_hash.is_empty()}),
    ))
}

pub(in crate::dashboard_handlers) async fn ensure_login_method(
    store: &UserStore,
    conn: &impl ConnectionTrait,
    user: &User,
    methods: &crate::settings::oauth::OAuthSettings,
) -> AppResult<()> {
    if !user.password_hash.is_empty()
        || store
            .identities(conn, &user.id)
            .await
            .map_err(internal)?
            .iter()
            .any(|link| link.enabled(methods))
    {
        return Ok(());
    }
    if conn
        .query_one_raw(store.db.stmt(
            "SELECT 1 FROM user_passkeys WHERE user_id=$1 LIMIT 1",
            vec![user.id.clone().into()],
        ))
        .await
        .map_err(internal)?
        .is_some()
    {
        return Ok(());
    }
    Err(AppError::new(
        StatusCode::CONFLICT,
        "oauth_last_method",
        "keep at least one sign-in method",
    ))
}

pub(super) async fn unlink(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider): Path<Provider>,
) -> AppResult<Response> {
    let user = get_current_user(&headers, &state).await?;
    let db = state.full_db();
    let methods = db.settings_store.oauth_settings().await.map_err(internal)?;
    let (tx, current) = lock_account(&db.user_store, &user.id).await?;
    tx.execute_raw(db.user_store.db.stmt(
        "DELETE FROM user_identities WHERE provider=$1 AND user_id=$2",
        vec![provider.id().into(), user.id.into()],
    ))
    .await
    .map_err(internal)?;
    ensure_login_method(&db.user_store, &*tx, &current, &methods).await?;
    tx.commit().await.map_err(internal)?;
    Ok(private(json!({"success":true})))
}
