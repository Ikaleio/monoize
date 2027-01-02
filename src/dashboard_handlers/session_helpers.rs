use crate::app::{AppState, DbServices};
use crate::users::store::access_tokens::TokenGrant;
use crate::users::{User, UserRole, UserStore};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use monoize_core::error::{AppError, AppResult};
use std::cell::Cell;
use std::sync::Arc;

pub(super) fn is_valid_username(username: &str) -> bool {
    (3..=22).contains(&username.len())
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(super) fn is_reserved_internal_username(username: &str) -> bool {
    UserStore::is_reserved_internal_username(username)
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let (scheme, token) = headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("Bearer")
        .then(|| token.trim_start())
}

pub(crate) fn access_token(headers: &HeaderMap) -> Option<&str> {
    bearer_token(headers).filter(|token| token.starts_with("mat_"))
}

pub(super) fn extract_session_token(headers: &HeaderMap) -> Option<String> {
    // Ignore foreign bearer tokens injected by a reverse proxy so the
    // dashboard session cookie still authenticates the request.
    bearer_token(headers)
        .filter(|token| token.starts_with("mat_") || token.starts_with("urp_session_"))
        .map(str::to_owned)
        .or_else(|| extract_session_from_cookie(headers))
}

fn extract_session_from_cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .and_then(|cookies| {
            cookies
                .split(';')
                .map(|c| c.trim())
                .find(|c| c.starts_with("monoize_session="))
                .and_then(|c| c.strip_prefix("monoize_session="))
                .filter(|v| !v.is_empty())
                .map(|s| s.to_string())
        })
}

pub(crate) async fn get_current_user(headers: &HeaderMap, state: &AppState) -> AppResult<User> {
    session_user(headers, &state.full_db().user_store).await
}

#[derive(Clone, Copy)]
pub struct TokenAccess {
    pub read_only: bool,
}

impl TokenAccess {
    pub(crate) fn is_read_only(access: Option<axum::Extension<Self>>) -> bool {
        access.is_some_and(|access| access.read_only)
    }
}

tokio::task_local! {
    // Existing handlers pass only headers, not extensions. Hand the resolved user to the
    // matching bearer once, within this request; never cache identities between requests.
    static TOKEN_USER: (HeaderValue, Cell<Option<User>>);
}

async fn authenticate_token(token: &str, store: &UserStore) -> AppResult<TokenGrant> {
    let mut grant = store
        .resolve_access_token(token)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| {
            AppError::new(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "invalid or expired access token",
            )
        })?;
    require_enabled(&grant.user)?;
    grant.user.role = if grant.admin && grant.user.role.can_manage_users() {
        UserRole::Admin
    } else {
        UserRole::User
    };
    Ok(grant)
}

fn restricted_route(method: &Method, path: &str, owner_id: &str) -> bool {
    if path == "/dashboard/auth" || path.starts_with("/dashboard/auth/") {
        return !matches!(*method, Method::GET | Method::HEAD) || path != "/dashboard/auth/me";
    }
    if path == "/dashboard/access-tokens" || path.starts_with("/dashboard/access-tokens/") {
        return true;
    }
    let Some(target) = path.strip_prefix("/dashboard/users/") else {
        return false;
    };
    let (id, resource) = target.split_once('/').unwrap_or((target, ""));
    if matches!(
        resource,
        "balance-adjustments" | "billing-plan-subscription"
    ) {
        return false;
    }
    // Match the decoded ID used by Path, including a percent-encoded owner ID.
    !matches!(*method, Method::GET | Method::HEAD)
        && percent_encoding::percent_decode_str(id).eq(owner_id.bytes())
}

pub(crate) async fn guard_token(
    State(db): State<Arc<DbServices>>,
    mut request: Request,
    next: Next,
) -> AppResult<Response> {
    let Some(token) = access_token(request.headers()) else {
        return Ok(next.run(request).await);
    };
    let grant = authenticate_token(token, &db.user_store).await?;
    if restricted_route(request.method(), request.uri().path(), &grant.user.id) {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "token_not_allowed",
            "this operation requires a session; sign in to the dashboard",
        ));
    }
    if grant.read_only && !matches!(*request.method(), Method::GET | Method::HEAD) {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "token_read_only",
            "this token is read-only; use a token with write access",
        ));
    }
    let bearer = request.headers()[header::AUTHORIZATION].clone();
    request.extensions_mut().insert(TokenAccess {
        read_only: grant.read_only,
    });
    Ok(TOKEN_USER
        .scope((bearer, Cell::new(Some(grant.user))), next.run(request))
        .await)
}

pub(crate) async fn session_user(headers: &HeaderMap, user_store: &UserStore) -> AppResult<User> {
    if let Some(token) = access_token(headers) {
        if let Ok(Some(user)) = TOKEN_USER.try_with(|(bearer, user)| {
            if headers.get(header::AUTHORIZATION) == Some(bearer) {
                user.take()
            } else {
                None
            }
        }) {
            return Ok(user);
        }
        // /metrics and /presets also use require_admin, outside the dashboard router.
        return Ok(authenticate_token(token, user_store).await?.user);
    }
    let token = extract_session_token(headers).ok_or_else(|| {
        AppError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing dashboard session",
        )
    })?;

    let session = user_store
        .get_session_by_token(&token)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| {
            AppError::new(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "invalid or expired session",
            )
        })?;

    let user = user_store
        .get_user_by_id(&session.user_id)
        .await
        .map_err(|e| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e))?
        .ok_or_else(|| AppError::new(StatusCode::UNAUTHORIZED, "unauthorized", "user not found"))?;

    require_enabled(&user)?;
    Ok(user)
}

fn require_enabled(user: &User) -> AppResult<()> {
    if !user.enabled {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "user account is disabled",
        ));
    }

    Ok(())
}

pub(crate) async fn require_admin(headers: &HeaderMap, state: &AppState) -> AppResult<User> {
    let user = get_current_user(headers, state).await?;
    if !user.role.can_manage_users() {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "admin access required",
        ));
    }
    Ok(user)
}

/// Like [`require_manageable_user`], for balance and plan. The role cap of access tokens protects
/// the accounts of administrators, not their money, so the stored role of the caller decides.
pub(crate) async fn require_fundable_user(
    state: &AppState,
    current_user: &User,
    user_id: &str,
) -> AppResult<User> {
    let caller = require_manageable_user(state, current_user, &current_user.id).await?;
    require_manageable_user(state, &caller, user_id).await
}

pub(crate) async fn require_manageable_user(
    state: &AppState,
    current_user: &User,
    user_id: &str,
) -> AppResult<User> {
    let target_user = state
        .full_db()
        .user_store
        .get_user_by_id(user_id)
        .await
        .map_err(|error| AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", error))?
        .ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "not_found", "user not found"))?;
    if current_user.id != target_user.id && !current_user.role.can_assign_role(target_user.role) {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "sign in as a super admin to manage another administrator's account",
        ));
    }
    Ok(target_user)
}
