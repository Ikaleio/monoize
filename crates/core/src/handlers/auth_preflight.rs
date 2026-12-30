use super::*;

pub async fn auth_tenant(
    headers: &HeaderMap,
    state: &Gateway,
) -> AppResult<crate::auth::AuthResult> {
    auth_tenant_with_gemini_key(headers, state, None).await
}

/// AK1: `gemini_key` is the Gemini-endpoint credential, from `x-goog-api-key` or the `key`
/// query pair, tried after `Authorization` and `x-api-key`.
pub(super) async fn auth_tenant_with_gemini_key(
    headers: &HeaderMap,
    state: &Gateway,
    gemini_key: Option<&str>,
) -> AppResult<crate::auth::AuthResult> {
    let mut auth = state.host.authenticate(headers, gemini_key).await?;
    check_ip_whitelist(&auth, headers)?;
    if let Some(id) = &auth.pinned_channel_id {
        state.pin_channel(id, &mut auth.effective_groups).await?;
    }
    Ok(auth)
}
