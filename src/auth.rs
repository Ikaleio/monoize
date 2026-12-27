use crate::exact_decimal::Multiplier;
use crate::media::MediaPolicy;
use crate::transforms::TransformRuleConfig;
use crate::urp::compat::wire::DownstreamWireOptions;
use crate::users::{
    RequestCaptureMode, RequestCaptureRetention, ResponsesWsMode, UserStore,
    resolve_effective_groups, resolve_user_permitted_groups,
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
    pub media_policy: MediaPolicy,
    pub downstream_wire: DownstreamWireOptions,
    pub model_redirects: Vec<crate::users::CompiledModelRedirectRule>,
    pub effective_groups: Option<Vec<String>>,
    /// Key-level allowed models (empty = unrestricted).
    pub model_limits: Vec<String>,
    /// Active billing-plan allowed models (empty = unrestricted).
    pub plan_model_limits: Vec<String>,
    pub ip_whitelist: Vec<String>,
    pub sub_account_enabled: bool,
    pub sub_account_balance_nano: String,
    pub reasoning_envelope_enabled: bool,
    pub request_capture_mode: RequestCaptureMode,
    pub request_capture_retention: RequestCaptureRetention,
    pub responses_ws_mode: ResponsesWsMode,
    /// Downstream caller credential retained only when an upstream uses `forward_client_key`.
    pub passthrough_api_key: Option<String>,
}

impl AuthResult {
    /// Combined model allowlist across the API key and any active subscription plan.
    /// Returns `None` when unrestricted, or `Some(allowed)` (which may be empty if
    /// the key and plan allowlists are disjoint).
    pub fn effective_model_allowlist(&self) -> Option<Vec<String>> {
        match (
            self.model_limits.is_empty(),
            self.plan_model_limits.is_empty(),
        ) {
            (true, true) => None,
            (false, true) => Some(self.model_limits.clone()),
            (true, false) => Some(self.plan_model_limits.clone()),
            (false, false) => Some(
                self.model_limits
                    .iter()
                    .filter(|model| self.plan_model_limits.iter().any(|p| p == *model))
                    .cloned()
                    .collect(),
            ),
        }
    }

    /// Flat allowlist for caches/indexing (empty means unrestricted unless both
    /// `model_limits` and `plan_model_limits` are non-empty and disjoint).
    pub fn effective_model_limits(&self) -> Vec<String> {
        self.effective_model_allowlist().unwrap_or_default()
    }

    pub fn allows_model(&self, logical_model: &str) -> bool {
        match self.effective_model_allowlist() {
            None => true,
            Some(allowed) => allowed.iter().any(|model| model == logical_model),
        }
    }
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
        if !token.starts_with("sk-") || token.len() < 12 {
            return None;
        }
        let store = user_store?;
        let (api_key, user) = match store.validate_api_key(token).await {
            Ok(candidate) => candidate?,
            Err(e) => {
                tracing::error!(error = %e, "API key validation failed due to internal error");
                return None;
            }
        };
        if crate::runtime_settings::current().node_role == "replica" {
            store.wait_for_prior_charges(&user.id).await;
        }
        let plan_access = match store.get_active_billing_plan_access(&user.id).await {
            Ok(access) => access,
            Err(error) => {
                tracing::error!(user_id = %user.id, error = %error, "API key subscription lookup failed");
                return None;
            }
        };
        let groups = match store.routing_groups().await {
            Ok(groups) => groups,
            Err(error) => {
                tracing::error!(user_id = %user.id, error = %error, "API key group registry lookup failed");
                return None;
            }
        };
        let (plan_group_ids, plan_model_limits) = match plan_access {
            Some((g, m)) => (Some(g), m),
            None => (None, Vec::new()),
        };
        let permitted_groups =
            resolve_user_permitted_groups(&user, &groups, plan_group_ids.as_deref());
        let effective_groups = Some(resolve_effective_groups(
            api_key.group_routing_mode,
            &api_key.group_ids,
            &permitted_groups,
        ));
        Some(AuthResult {
            client_session_ids: Vec::new(),
            tenant_id: user.id.clone(),
            user_id: Some(user.id),
            username: Some(user.username),
            user_role: user.role,
            api_key_id: Some(api_key.id),
            api_key_name: Some(api_key.name),
            internal_source: None,
            max_multiplier: api_key.max_multiplier,
            transforms: api_key.transforms,
            media_policy: api_key.media_policy,
            downstream_wire: api_key.downstream_wire,
            model_redirects: api_key.compiled_model_redirects,
            effective_groups,
            model_limits: api_key.model_limits,
            plan_model_limits,
            ip_whitelist: api_key.ip_whitelist,
            sub_account_enabled: api_key.sub_account_enabled,
            sub_account_balance_nano: api_key.sub_account_balance_nano,
            reasoning_envelope_enabled: api_key.reasoning_envelope_enabled,
            request_capture_mode: api_key.request_capture_mode,
            request_capture_retention: api_key.request_capture_retention,
            responses_ws_mode: api_key.responses_ws_mode,
            passthrough_api_key: None,
        })
    }
}

pub struct LiteRequestSummary<'a> {
    pub request_id: Option<&'a str>,
    pub logical_model: &'a str,
    pub upstream_model: &'a str,
    pub provider_id: &'a str,
    pub channel_id: &'a str,
    pub is_stream: bool,
    pub client_gone: bool,
    pub duration_ms: u64,
    pub ttfb_ms: Option<u64>,
    pub ttft_ms: Option<u64>,
    pub usage: Option<&'a crate::urp::TokenCounts>,
    pub dispatch: Option<crate::upstream_websocket::UpstreamDispatch>,
}

pub struct LiteRequestError<'a> {
    pub request_id: Option<&'a str>,
    pub logical_model: &'a str,
    pub provider_id: Option<&'a str>,
    pub channel_id: Option<&'a str>,
    pub is_stream: bool,
    pub status: u16,
    pub code: &'a str,
    pub message: &'a str,
    pub duration_ms: u64,
}

pub trait LiteGateway: Send + Sync + 'static {
    fn check_ingress(
        &self,
        request: &mut axum::extract::Request,
    ) -> Result<(), Box<axum::response::Response>>;

    fn authenticate(
        &self,
        headers: &axum::http::HeaderMap,
        gemini_key: Option<&str>,
    ) -> crate::error::AppResult<AuthResult>;

    /// Only a transparent, single-channel Lite bridge can delegate model discovery.
    fn model_list_upstream(&self) -> Option<std::sync::Arc<crate::lite::ModelListUpstream>> {
        None
    }

    fn stealth_fallback(&self) -> bool;

    fn log_request_summary(&self, summary: LiteRequestSummary<'_>);

    fn log_request_error(&self, error: LiteRequestError<'_>);
}
