use crate::exact_decimal::Multiplier;
use crate::transforms::TransformRuleConfig;
use crate::users::{
    RequestCaptureMode, RequestCaptureRetention, ResponsesWsMode, UserStore,
    resolve_effective_groups,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InternalRequestSource {
    Playground,
    ImageGeneration,
    ImageEdit,
}

impl InternalRequestSource {
    pub const fn request_kind(self) -> &'static str {
        match self {
            Self::Playground => "playground",
            Self::ImageGeneration => "image_generation",
            Self::ImageEdit => "image_edit",
        }
    }
}

/// Forwarding authorization resolved from an API key or an internal dashboard source.
#[derive(Clone, Debug)]
pub struct AuthResult {
    /// Untrusted client identifiers for request logs only. Never used for authorization or routing.
    pub client_session_ids: Vec<String>,
    pub tenant_id: String,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub user_role: crate::users::UserRole,
    pub api_key_id: Option<String>,
    pub api_key_name: Option<String>,
    pub internal_source: Option<InternalRequestSource>,
    pub max_multiplier: Option<Multiplier>,
    pub transforms: Vec<TransformRuleConfig>,
    pub model_redirects: Vec<crate::users::CompiledModelRedirectRule>,
    pub effective_groups: Option<Vec<String>>,
    pub model_limits_enabled: bool,
    pub model_limits: Vec<String>,
    pub ip_whitelist: Vec<String>,
    pub sub_account_enabled: bool,
    pub sub_account_balance_nano: String,
    pub reasoning_envelope_enabled: bool,
    pub request_capture_mode: RequestCaptureMode,
    pub request_capture_retention: RequestCaptureRetention,
    pub responses_ws_mode: ResponsesWsMode,
}

#[derive(Clone)]
pub struct AuthState;

impl Default for AuthState {
    fn default() -> Self {
        Self::new()
    }
}

impl AuthState {
    pub fn new() -> Self {
        Self
    }

    /// Authenticate a token using database API keys.
    ///
    /// For database API keys, the user_id is used as the tenant_id for isolation.
    pub async fn authenticate_token(
        &self,
        token: &str,
        user_store: Option<&UserStore>,
    ) -> Option<AuthResult> {
        if token.starts_with("sk-")
            && token.len() >= 12
            && let Some(store) = user_store
        {
            match store.validate_api_key(token).await {
                Ok(Some((api_key, user))) => {
                    // Replica preflight reads pending deductions before plan
                    // lookup. A preceding EOF must have published its debit.
                    if crate::runtime_settings::current().node_role == "replica" {
                        store.wait_for_prior_charges(&user.id).await;
                    }
                    // Read the ceiling outside the key cache so subscription
                    // changes and expiry apply to every authenticated request.
                    let plan_group_ids = match store
                        .get_active_billing_plan_group_ids(&user.id)
                        .await
                    {
                        Ok(groups) => groups,
                        Err(error) => {
                            tracing::error!(user_id = %user.id, error = %error, "API key subscription lookup failed");
                            return None;
                        }
                    };
                    // GR-I4: API-key auth always yields a concrete ordered list;
                    // `None` is reserved for internal system traffic.
                    let effective_groups = Some(resolve_effective_groups(
                        &user.group_id,
                        api_key.use_user_group,
                        &api_key.group_ids,
                        plan_group_ids.as_deref(),
                    ));
                    return Some(AuthResult {
                        client_session_ids: Vec::new(),
                        tenant_id: user.id.clone(),
                        user_id: Some(user.id),
                        username: Some(user.username.clone()),
                        user_role: user.role,
                        api_key_id: Some(api_key.id),
                        api_key_name: Some(api_key.name),
                        internal_source: None,
                        max_multiplier: api_key.max_multiplier,
                        transforms: api_key.transforms,
                        model_redirects: api_key.compiled_model_redirects,
                        effective_groups,
                        model_limits_enabled: api_key.model_limits_enabled,
                        model_limits: api_key.model_limits,
                        ip_whitelist: api_key.ip_whitelist,
                        sub_account_enabled: api_key.sub_account_enabled,
                        sub_account_balance_nano: api_key.sub_account_balance_nano,
                        reasoning_envelope_enabled: api_key.reasoning_envelope_enabled,
                        request_capture_mode: api_key.request_capture_mode,
                        request_capture_retention: api_key.request_capture_retention,
                        responses_ws_mode: api_key.responses_ws_mode,
                    });
                }
                Ok(None) => {}
                Err(e) => {
                    tracing::error!(error = %e, "API key validation failed due to internal error");
                }
            }
        }
        None
    }
}
