use crate::capture::{RequestCaptureMode, RequestCaptureRetention};
use crate::exact_decimal::Multiplier;
use crate::media::MediaPolicy;
use crate::monoize_routing::ResponsesWsMode;
use crate::transforms::TransformRuleConfig;
use crate::urp::compat::wire::DownstreamWireOptions;
/// Identity, limits and forwarding policy supplied by the host.
#[derive(Clone, Debug)]
pub struct AuthResult {
    /// Untrusted client identifiers for request logs only. Never used for authorization or routing.
    pub client_session_ids: Vec<String>,
    /// Original model for request logs and implicit output modalities, only on a redirect.
    pub requested_model: Option<String>,
    pub tenant_id: String,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub api_key_id: Option<String>,
    pub api_key_name: Option<String>,
    pub internal_source: Option<&'static str>,
    pub pinned_channel_id: Option<String>,
    pub max_multiplier: Option<Multiplier>,
    pub transforms: Vec<TransformRuleConfig>,
    pub media_policy: MediaPolicy,
    pub downstream_wire: DownstreamWireOptions,
    pub model_redirects: Vec<crate::monoize_routing::redirects::CompiledModelRedirectRule>,
    pub effective_groups: Option<Vec<String>>,
    /// Key-level allowed models (empty = unrestricted).
    pub model_limits: Vec<String>,
    /// Active billing-plan allowed models (empty = unrestricted).
    pub plan_model_limits: Vec<String>,
    pub ip_whitelist: Vec<String>,
    pub sub_account_enabled: bool,
    pub reasoning_envelope_enabled: bool,
    /// Preserve native signatures and recover from a rejected reasoning history.
    pub portable_reasoning: bool,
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

    pub fn allows_model(&self, logical_model: &str) -> bool {
        match self.effective_model_allowlist() {
            None => true,
            Some(allowed) => allowed.iter().any(|model| model == logical_model),
        }
    }
}
