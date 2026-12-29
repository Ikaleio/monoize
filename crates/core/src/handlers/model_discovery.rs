//! Discovery follows the key's redirects and group policy, then the same model and capability
//! overrides as generation. It describes the primary route, not a promise about failover.

use super::*;
use crate::auth::AuthResult;
use crate::monoize_routing::{
    ModelTokenLimits, MonoizeChannel, ResponsesOptions, ResponsesTransport,
};
use crate::urp::{
    Effort,
    capabilities::{
        COMMON_REASONING_EFFORTS, CapabilityCatalog, ReasoningStyle, ResolvedModelCapabilities,
    },
};

/// What the selected channel and catalog tell us. None means unknown, not unsupported.
#[derive(Debug, Default)]
pub struct ModelProfile {
    pub protocol: Option<ProviderType>,
    pub context_window: Option<i64>,
    pub input_limit: Option<i64>,
    pub output_limit: Option<i64>,
    pub image_input: Option<bool>,
    /// An empty list means that the model does not support reasoning levels.
    pub reasoning_levels: Option<Vec<Effort>>,
    pub websocket: Option<bool>,
    pub native_compaction: Option<bool>,
    pub image_generation: Option<bool>,
    /// Whether a translated search has a wire representation, not a guarantee of vendor access.
    pub web_search: Option<bool>,
}

/// All advertised models visible to the key, in catalog order. Limits are fetched in one batch.
pub async fn model_profiles(
    state: &Gateway,
    auth: AuthResult,
) -> AppResult<Vec<(String, ModelProfile)>> {
    let state = state.clone().for_request().await;
    let headers = HeaderMap::new();
    let access = Access::new(&auth, &headers);
    let models = visible_models(&state, &headers, auth).await?;
    let profiles = profiles(&state, models.iter(), access).await?;
    Ok(profiles
        .into_iter()
        .map(|(visible, profile)| (visible.id.to_string(), profile))
        .collect())
}

/// One visible model, or a concrete name served by a wildcard or redirect.
pub async fn model_profile(
    state: &Gateway,
    mut auth: AuthResult,
    id: &str,
) -> AppResult<ModelProfile> {
    let state = state.clone().for_request().await;
    let headers = HeaderMap::new();
    let access = Access::new(&auth, &headers);
    let routes = request_catalog(&state).await?;
    let advertised = routes.contains_exact_model(id);
    let (models, explicit);
    let model = if advertised {
        models = visible_models(&state, &headers, auth).await?;
        visible_model(&models, id)?
    } else {
        if id.trim().is_empty() || id.contains(['*', '?']) {
            return Err(model_not_found());
        }
        let mut request = urp::Request {
            model: id.to_owned(),
            ..Default::default()
        };
        apply_configured_model_redirects_to_model(&state, &mut request.model, &mut auth, None);
        if !auth.allows_model(&request.model) || !routes.contains_model(&request.model) {
            return Err(model_not_found());
        }
        resolve_model_suffix(&state, &mut request).await?;
        explicit = VisibleModel {
            id: Arc::from(id),
            target: Arc::from(request.model),
        };
        &explicit
    };
    let mut result = profiles(&state, std::iter::once(model), access).await?;
    let profile = result.pop().expect("one profile per visible model").1;
    if !advertised && profile.protocol.is_none() {
        return Err(model_not_found());
    }
    Ok(profile)
}

pub(super) struct Access {
    effective_groups: Option<Vec<String>>,
    max_multiplier: Option<Multiplier>,
}

impl Access {
    pub(super) fn new(auth: &AuthResult, headers: &HeaderMap) -> Self {
        Self {
            effective_groups: auth.effective_groups.clone(),
            max_multiplier: resolve_max_multiplier_header(headers, auth),
        }
    }
}

pub(super) async fn profiles<'a>(
    state: &Gateway,
    selected: impl ExactSizeIterator<Item = &'a VisibleModel>,
    ctx: Access,
) -> AppResult<Vec<(&'a VisibleModel, ModelProfile)>> {
    let routing_catalog = request_catalog(state).await?;
    let capability_catalog = state
        .request_config()
        .capabilities
        .get_or_try_init(|| state.capabilities.catalog())
        .await
        .map_err(|err| {
            AppError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "capability_store_error",
                err,
            )
        })?;
    let group_ratios = if ctx.max_multiplier.is_some() {
        Some(
            state
                .request_config()
                .session
                .group_ratios()
                .await
                .map_err(|e| {
                    AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", e)
                })?,
        )
    } else {
        None
    };
    let effective_groups =
        filter_effective_groups_by_max_multiplier(state, &ctx.effective_groups, ctx.max_multiplier)
            .await?;

    let mut resolved = Vec::with_capacity(selected.len());

    for visible in selected {
        let target = visible.target.as_ref();
        let providers = routing_catalog.providers_for_model(target);
        let primary = select_primary_channel(
            &providers,
            target,
            &effective_groups,
            ctx.max_multiplier,
            group_ratios,
        );
        let (upstream, profile) = match primary {
            Some(route) => {
                let upstream = resolve_upstream_model(target, &route.channel.models[target]);
                let profile = route.describe(state, capability_catalog, target, &upstream);
                (Some(upstream), profile)
            }
            None => (None, ModelProfile::default()),
        };
        resolved.push((visible, upstream, profile));
    }

    let mut seen = HashSet::with_capacity(resolved.len());
    let metadata_keys: Vec<_> = resolved
        .iter()
        .flat_map(|(visible, upstream, _)| {
            std::iter::once(visible.target.as_ref()).chain(upstream.as_deref())
        })
        .filter(|key| seen.insert(*key))
        .collect();
    let limits = state
        .host
        .token_limits(&metadata_keys)
        .await
        .map_err(|err| {
            AppError::new(StatusCode::INTERNAL_SERVER_ERROR, "model_store_error", err)
        })?;

    Ok(resolved
        .into_iter()
        .map(|(visible, upstream, mut profile)| {
            let metadata = limits
                .get(visible.target.as_ref())
                .or_else(|| upstream.as_deref().and_then(|id| limits.get(id)));
            if let Some(metadata) = metadata {
                profile.apply_limits(metadata);
            }
            (visible, profile)
        })
        .collect())
}

impl ModelProfile {
    fn apply_limits(&mut self, metadata: &ModelTokenLimits) {
        let input = metadata.max_input_tokens.filter(|&limit| limit > 0);
        let context = metadata.max_tokens.filter(|&limit| limit > 0);
        self.input_limit = input.or(context);
        self.context_window = context.or(input);
        self.output_limit = metadata
            .max_output_tokens
            .filter(|&limit| limit > 0)
            .or(self.output_limit);
    }
}

#[derive(Clone, Copy)]
struct Upstream<'a> {
    provider: &'a MonoizeProvider,
    channel: &'a MonoizeChannel,
    protocol: ProviderType,
    dialect: Option<urp::ChatDialect>,
    responses: ResponsesOptions,
}

impl Upstream<'_> {
    fn describe(
        &self,
        state: &Gateway,
        catalog: &CapabilityCatalog,
        target: &str,
        upstream: &str,
    ) -> ModelProfile {
        use ProviderType::*;
        let protocol = self.protocol;
        let patch = self.channel.model_capability_patch(target);
        let caps = catalog.resolve_for_channel(
            protocol.wire(),
            self.dialect,
            upstream,
            target,
            [
                &state.request_config().runtime.global_capability_overrides,
                &self.provider.capability_overrides,
            ],
            patch.as_ref(),
        );
        let websocket = match protocol {
            Responses if self.responses.transport != ResponsesTransport::Http => {
                effective_websocket_supported(state, self.channel)
            }
            Urp => None,
            _ => Some(false),
        };
        // A protocol accepting a tool or a compaction request does not prove model support.
        let native_compaction = match protocol {
            Responses | Messages | Urp => None,
            _ => Some(false),
        };
        let image_input = (caps.supports_media_resolution
            || matches!(protocol, OpenaiImage | OpenrouterImage))
        .then_some(true);
        let image_generation = match protocol {
            OpenaiImage | OpenrouterImage => Some(true),
            Messages => Some(false),
            _ if caps.image_output || caps.responses_image_tool_model_passthrough => Some(true),
            _ => patch.as_ref().and_then(|patch| patch.image_output),
        };
        let web_search = protocol.wire().map(|protocol| {
            let wire = urp::Target {
                protocol,
                dialect: self.dialect.unwrap_or(urp::ChatDialect::Generic),
            };
            urp::compat::supports_web_search(wire, upstream)
        });
        ModelProfile {
            protocol: Some(protocol),
            output_limit: caps.default_max_tokens.and_then(|n| i64::try_from(n).ok()),
            reasoning_levels: (protocol != Urp).then(|| reasoning_levels(&caps)),
            image_input,
            websocket,
            native_compaction,
            image_generation,
            web_search,
            ..ModelProfile::default()
        }
    }
}

fn provider_eligible(
    provider: &MonoizeProvider,
    effective_groups: &Option<Vec<String>>,
    max_multiplier: Option<Multiplier>,
    group_ratios: Option<&HashMap<String, String>>,
) -> bool {
    if !provider.enabled
        || !crate::monoize_routing::groups::is_provider_group_eligible(
            &provider.group_ids,
            effective_groups,
        )
    {
        return false;
    }
    if effective_groups.is_some() {
        return true;
    }
    let Some(max) = max_multiplier else {
        return true;
    };
    let Some(ratios) = group_ratios else {
        return true;
    };
    provider.group_ids.iter().any(|group_id| {
        ratios
            .get(group_id.as_str())
            .and_then(|raw| Multiplier::parse(raw).ok())
            .unwrap_or(Multiplier::ONE)
            <= max
    })
}

/// Deterministically picks the primary eligible generation channel for `target`,
/// matching routing's group rank and provider priority order, then highest channel weight.
fn select_primary_channel<'a>(
    providers: &'a [MonoizeProvider],
    target: &str,
    effective_groups: &Option<Vec<String>>,
    max_multiplier: Option<Multiplier>,
    group_ratios: Option<&HashMap<String, String>>,
) -> Option<Upstream<'a>> {
    // With the rank and the position of its provider.
    let mut best: Option<(usize, usize, Upstream<'a>)> = None;

    for (provider_index, provider) in providers.iter().enumerate() {
        if !provider_eligible(provider, effective_groups, max_multiplier, group_ratios) {
            continue;
        }
        let rank = crate::monoize_routing::groups::provider_group_rank(
            &provider.group_ids,
            effective_groups,
        );
        if best.is_some_and(|(best_rank, best_idx, ..)| {
            (rank, provider_index) >= (best_rank, best_idx)
        }) {
            continue;
        }
        let mut best_channel: Option<(i32, Upstream<'a>)> = None;
        for channel in &provider.channels {
            if !channel.models.contains_key(target) {
                continue;
            }
            let (protocol, dialect, responses) = channel.effective_api_type(target);
            if protocol.is_decision_only() {
                continue;
            }
            if best_channel.is_none_or(|(best_weight, ..)| channel.weight > best_weight) {
                let route = Upstream {
                    provider,
                    channel,
                    protocol,
                    dialect,
                    responses,
                };
                best_channel = Some((channel.weight, route));
            }
        }
        if let Some((_, upstream)) = best_channel {
            best = Some((rank, provider_index, upstream));
        }
    }

    best.map(|(.., upstream)| upstream)
}

fn reasoning_levels(caps: &ResolvedModelCapabilities) -> Vec<Effort> {
    let raw: &[Effort] = match caps.reasoning_style {
        ReasoningStyle::Unsupported => &[],
        ReasoningStyle::Budget if caps.supported_efforts.is_empty() => COMMON_REASONING_EFFORTS,
        ReasoningStyle::Effort | ReasoningStyle::AdaptiveEffort | ReasoningStyle::Budget => {
            &caps.supported_efforts
        }
    };
    let mut efforts = Vec::with_capacity(raw.len());
    for effort in raw {
        if !efforts.contains(effort) {
            efforts.push(effort.clone());
        }
    }
    efforts
}
