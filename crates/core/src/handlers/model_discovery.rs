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
        COMMON_REASONING_EFFORTS, CapabilityCatalog, ParsedModelId, ReasoningStyle,
        ResolvedModelCapabilities,
    },
};

/// What the selected channel and catalog tell us. None means unknown, not unsupported.
#[derive(Debug, Default)]
pub struct ModelProfile {
    pub protocol: Option<ProviderType>,
    pub context_window: Option<i64>,
    /// Normal working band, which may be smaller than the absolute API limit.
    working: Option<i64>,
    pub input_limit: Option<i64>,
    pub output_limit: Option<i64>,
    pub image_input: Option<bool>,
    /// The channel accepts image requests but not conversations with client tools.
    pub image_only: bool,
    /// The normalized model actually selected by the channel, not its public alias.
    pub canonical: String,
    upstream: Option<String>,
    catalog_efforts: bool,
    catalog_output: bool,
    pub(crate) tool_search: Option<bool>,
    pub(crate) priority: Option<bool>,
    pub(crate) original_detail: bool,
    pub(crate) restrict_efforts: bool,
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
            profile.upstream = upstream.filter(|name| name != &profile.canonical);
            (visible, profile)
        })
        .collect())
}

impl ModelProfile {
    /// A working size for clients that would otherwise delay compaction until the more
    /// expensive part of the context window. A hard model limit is not a working size.
    pub fn working_window(&self) -> Option<i64> {
        let context = self.context_window?;
        let input = self.input_limit.unwrap_or(context);
        Some(context.min(input).min(self.working.unwrap_or(272_000)))
    }

    /// A generic protocol default isn't evidence about a model's own limits or controls.
    pub fn needs_metadata(&self) -> bool {
        !self.image_only
            && self.protocol.is_some()
            && (self.context_window.is_none()
                || self.output_limit.is_none()
                || self.image_input.is_none())
    }

    /// Complete only absent or generic fields. Match the selected upstream, never a public
    /// alias that may have been redirected to a different vendor by the key.
    pub fn supplement(&mut self, catalog: &crate::models_dev::Catalog) {
        let id = self.upstream.as_deref().unwrap_or(&self.canonical);
        let Some(hints) = catalog.lookup(id) else {
            return;
        };
        self.input_limit = hints.input.or(self.input_limit).or(hints.context);
        self.context_window = self.context_window.or(hints.context).or(hints.input);
        if let Some(band) = hints.working {
            self.working = Some(self.working.map_or(band, |old| old.min(band)));
        }
        self.image_input = self.image_input.or(hints.image);
        if self.catalog_output {
            self.output_limit = hints.output.or(self.output_limit);
        }
        if self.catalog_efforts
            && let Some(efforts) = &hints.efforts
        {
            self.reasoning_levels = Some(efforts.clone());
        }
    }

    fn apply_limits(&mut self, metadata: &ModelTokenLimits) {
        let input = metadata.max_input_tokens.filter(|&limit| limit > 0);
        let context = metadata.max_tokens.filter(|&limit| limit > 0);
        self.input_limit = input.or(context).or(self.input_limit);
        self.context_window = context.or(input).or(self.context_window);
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
        let resolution = catalog.resolve_for_channel(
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
        let caps = resolution.capabilities;
        let model = resolution.parsed;
        let overrides = &state.request_config().runtime.global_capability_overrides;
        let mut restrict_efforts = caps.reasoning_style == ReasoningStyle::Unsupported;
        let mut catalog_efforts = !restrict_efforts;
        let mut catalog_output = true;
        for rule in catalog.matched_patches(&resolution.matched_rule_ids) {
            catalog_efforts &= rule.supported_efforts.is_none() && rule.reasoning_style.is_none();
            catalog_output &= rule.default_max_tokens.is_none();
        }
        let mut tool_search = caps.supports_tool_search.then_some(true);
        let mut priority = caps.supports_priority.then_some(true);
        for rule in overrides
            .iter()
            .chain(&self.provider.capability_overrides)
            .filter(|rule| rule.matches_model(target))
            .map(|rule| &rule.patch)
            .chain(&patch)
        {
            restrict_efforts |= rule.supported_efforts.is_some();
            catalog_efforts &= rule.supported_efforts.is_none() && rule.reasoning_style.is_none();
            catalog_output &= rule.default_max_tokens.is_none();
            tool_search = rule.supports_tool_search.or(tool_search);
            priority = rule.supports_priority.or(priority);
        }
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
        let image_only = matches!(protocol, OpenaiImage | OpenrouterImage | Replicate)
            || caps.responses_image_tool_model_passthrough
            || (protocol == Gemini && caps.image_output);
        let vision = match model.family.as_str() {
            "gpt" => model.version >= Some((5, 0)) || model.canonical.starts_with("gpt-4o"),
            "gpt-daybreak-blue" | "gpt-daybreak-red" | "codex-auto-review" => true,
            "gemini-pro" | "gemini-flash" | "gemini-flash-lite" => true,
            family if family.starts_with("claude-") => model.version >= Some((3, 0)),
            _ => false,
        };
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
        let context_window = context_window(&model);
        // The public Gemini Pro price changes beyond 200k. Modern Claude models with
        // a native 1M window use the same rate throughout. Unknown bands use the
        // gateway's historical working size, never an invented hard model limit.
        let working = match model.family.as_str() {
            "gemini-pro" => Some(200_000),
            family if family.starts_with("claude-") => context_window,
            _ => None,
        };
        ModelProfile {
            protocol: Some(protocol),
            context_window,
            working,
            input_limit: context_window,
            output_limit: caps
                .default_max_tokens
                .and_then(|n| i64::try_from(n).ok())
                .or_else(|| output_limit(&model)),
            reasoning_levels: (protocol != Urp).then(|| reasoning_levels(&caps)),
            image_input: (vision || image_only || caps.supports_media_resolution).then_some(true),
            image_only,
            original_detail: caps.supports_media_resolution
                || (protocol == Responses
                    && model.family == "gpt"
                    && model.version >= Some((5, 4))),
            restrict_efforts,
            tool_search: tool_search.or(matches!(protocol, Messages | Gemini).then_some(true)),
            priority,
            canonical: model.canonical,
            upstream: None,
            catalog_efforts,
            catalog_output,
            websocket,
            native_compaction,
            image_generation,
            web_search,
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

fn long_context_gpt(model: &ParsedModelId) -> bool {
    matches!(
        model.canonical.as_str(),
        "gpt-5.4"
            | "gpt-5.5"
            | "gpt-5.6-luna"
            | "gpt-5.6-terra"
            | "gpt-5.6-sol"
            | "gpt-6-luna"
            | "gpt-6-sol"
            | "gpt-6-astra"
            | "gpt-6.1-terra"
            | "gpt-6.1-sol"
            | "gpt-6.2-astra"
            | "gpt-6.2-sol"
            | "gpt-6.3-astra"
    )
}

fn output_limit(model: &ParsedModelId) -> Option<i64> {
    if long_context_gpt(model) {
        return Some(128_000);
    }
    match model.family.as_str() {
        "gemini-pro" | "gemini-flash" | "gemini-flash-lite" if model.version >= Some((2, 5)) => {
            Some(65_536)
        }
        _ => None,
    }
}

/// Published model limits, used only when the host has no more specific route metadata.
fn context_window(model: &ParsedModelId) -> Option<i64> {
    let version = model.version?;
    match model.family.as_str() {
        "gpt" if long_context_gpt(model) => Some(1_050_000),
        "claude-sonnet" | "claude-opus" if version >= (4, 6) => Some(1_000_000),
        "claude-fable" | "claude-mythos" | "claude-haiku" if version >= (5, 0) => Some(1_000_000),
        "claude-sonnet" | "claude-opus" | "claude-haiku" if version >= (3, 0) => Some(200_000),
        "gemini-pro" | "gemini-flash" | "gemini-flash-lite" if version >= (2, 5) => Some(1_048_576),
        _ => None,
    }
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
