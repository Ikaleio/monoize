use super::*;
use monoize_core::monoize_routing::AffinityFailbackMode;

// Collect before compilation turns exact models into unordered hash maps.
pub(in crate::lite) fn exact_models<'a>(
    upstreams: &'a [LiteUpstreamConfig],
    advertised: &'a [String],
) -> Vec<String> {
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |id: &'a String| {
        if !id.contains(['*', '?']) && seen.insert(id.as_str()) {
            ids.push(id.clone());
        }
    };
    for upstream in upstreams {
        if upstream.enabled == Some(false) {
            continue;
        }
        let shared = &upstream.channel;
        for channel in upstream
            .channels
            .as_deref()
            .unwrap_or(std::slice::from_ref(shared))
        {
            if channel.enabled == Some(false) || channel.weight.or(shared.weight) == Some(0) {
                continue;
            }
            match channel.models.as_ref().or(shared.models.as_ref()) {
                Some(ModelSpec::Names(names)) => names.iter().for_each(&mut add),
                Some(ModelSpec::Mapping(table)) => table.keys().for_each(&mut add),
                None => {}
            }
        }
    }
    advertised.iter().for_each(add);
    ids
}

#[derive(Deserialize)]
pub(in crate::lite) struct LiteUpstreamConfig {
    pub id: String,
    name: Option<String>,
    #[serde(default)]
    media_policy: monoize_core::media::MediaPolicy,
    #[serde(default)]
    capability_overrides: Vec<monoize_core::urp::capabilities::ScopedCapabilityOverride>,
    #[serde(default)]
    transforms: Vec<monoize_core::transforms::TransformRuleConfig>,
    #[serde(default)]
    forwarding: Forwarding,
    request_timeout_ms: Option<u64>,
    enabled: Option<bool>,
    max_retries: Option<i32>,
    channel_max_retries: Option<i32>,
    channel_retry_interval_ms: Option<i32>,
    circuit_breaker_enabled: Option<bool>,
    per_model_circuit_break: Option<bool>,
    honor_rate_limit: Option<bool>,
    active_probe_interval_seconds: Option<u64>,
    active_probe_success_threshold: Option<u32>,
    active_probe_model: Option<String>,
    active_probe_stream: Option<bool>,
    channels: Option<Vec<LiteChannelConfig>>,
    #[serde(flatten)]
    channel: LiteChannelConfig,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct LiteChannelConfig {
    id: Option<String>,
    name: Option<String>,
    protocol: Option<String>,
    base_url: Option<String>,
    api_key: Option<String>,
    api_key_env: Option<String>,
    forward_client_key: Option<bool>,
    models: Option<ModelSpec>,
    proxy_url: Option<String>,
    ip_version: Option<IpVersion>,
    extra_headers: Option<BTreeMap<String, String>>,
    responses: Option<ResponsesOptions>,
    chat_dialect: Option<ChatDialect>,
    websocket_supported: Option<bool>,
    model_overrides: Option<Vec<ChannelModelOverride>>,
    enabled: Option<bool>,
    honor_rate_limit: Option<bool>,
    active_probe_interval_seconds: Option<u64>,
    active_probe_success_threshold: Option<u32>,
    active_probe_model: Option<String>,
    active_probe_stream: Option<bool>,
    passive_failure_count_threshold: Option<u32>,
    passive_cooldown_seconds: Option<u64>,
    passive_window_seconds: Option<u64>,
    passive_rate_limit_cooldown_seconds: Option<u64>,
    affinity_enabled: Option<bool>,
    affinity_idle_ttl_seconds: Option<u64>,
    affinity_failback_mode: Option<AffinityFailbackMode>,
    affinity_failback_delay_seconds: Option<u64>,
    session_affinity_auto: Option<bool>,
    weight: Option<i32>,
}

#[derive(Clone, Deserialize)]
#[serde(
    untagged,
    expecting = "models must be a list of names or a table of targets"
)]
enum ModelSpec {
    Names(Vec<String>),
    Mapping(toml::Table),
}

pub(in crate::lite) fn ordered_pairs(
    table: toml::Table,
) -> impl Iterator<Item = Result<(String, String), String>> {
    table.into_iter().map(|(pattern, value)| match value {
        toml::Value::String(target) => Ok((pattern, target)),
        _ => Err(format!("target for '{pattern}' must be a string")),
    })
}

impl ModelSpec {
    fn populate(self, channel: &mut MonoizeChannel) -> Result<(), String> {
        let mut insert = |name: String, redirect| {
            if name.trim().is_empty() {
                return Err("model name must not be empty");
            }
            let entry = MonoizeModelEntry { redirect };
            if name.contains(['*', '?']) {
                channel.wildcard_models.push((name, entry));
            } else {
                channel.models.insert(name, entry);
            }
            Ok(())
        };
        match self {
            Self::Names(names) => {
                for name in names {
                    insert(name, None)?;
                }
            }
            Self::Mapping(table) => {
                for entry in ordered_pairs(table) {
                    let (name, target) = entry?;
                    insert(name, (!target.is_empty()).then_some(target))?;
                }
            }
        }
        if !channel.has_any_models() {
            return Err("models must not be empty".into());
        }
        Ok(())
    }
}

pub(in crate::lite) fn protocol(raw: &str) -> Result<MonoizeProviderType, String> {
    let name = match raw {
        "chat" | "openai_chat" => "chat_completion",
        "anthropic" => "messages",
        "image" => "openai_image",
        name => name,
    };
    MonoizeProviderType::from_str(name).ok_or_else(|| format!("unknown upstream protocol '{name}'"))
}

impl LiteChannelConfig {
    fn inherit(&mut self, shared: &Self) {
        self.base_url = self.base_url.take().or_else(|| shared.base_url.clone());
        self.protocol = self.protocol.take().or_else(|| shared.protocol.clone());
        self.models = self.models.take().or_else(|| shared.models.clone());
        self.proxy_url = self.proxy_url.take().or_else(|| shared.proxy_url.clone());
        self.ip_version = self.ip_version.or(shared.ip_version);
        self.extra_headers = self
            .extra_headers
            .take()
            .or_else(|| shared.extra_headers.clone());
        self.model_overrides = self
            .model_overrides
            .take()
            .or_else(|| shared.model_overrides.clone());
        self.responses = self.responses.or(shared.responses);
        self.chat_dialect = self.chat_dialect.or(shared.chat_dialect);
        self.websocket_supported = self.websocket_supported.or(shared.websocket_supported);
        self.weight = self.weight.or(shared.weight);
        self.passive_failure_count_threshold = self
            .passive_failure_count_threshold
            .or(shared.passive_failure_count_threshold);
        self.passive_cooldown_seconds = self
            .passive_cooldown_seconds
            .or(shared.passive_cooldown_seconds);
        self.passive_window_seconds = self
            .passive_window_seconds
            .or(shared.passive_window_seconds);
        self.passive_rate_limit_cooldown_seconds = self
            .passive_rate_limit_cooldown_seconds
            .or(shared.passive_rate_limit_cooldown_seconds);
        self.affinity_enabled = self.affinity_enabled.or(shared.affinity_enabled);
        self.affinity_idle_ttl_seconds = self
            .affinity_idle_ttl_seconds
            .or(shared.affinity_idle_ttl_seconds);
        self.affinity_failback_mode = self
            .affinity_failback_mode
            .or(shared.affinity_failback_mode);
        self.affinity_failback_delay_seconds = self
            .affinity_failback_delay_seconds
            .or(shared.affinity_failback_delay_seconds);
        self.session_affinity_auto = self.session_affinity_auto.or(shared.session_affinity_auto);
        if self.api_key.is_none() && self.api_key_env.is_none() && self.forward_client_key.is_none()
        {
            self.api_key.clone_from(&shared.api_key);
            self.api_key_env.clone_from(&shared.api_key_env);
            self.forward_client_key = shared.forward_client_key;
        }
    }

    fn compile(self, provider: &str, index: usize) -> Result<MonoizeChannel, String> {
        let id = self
            .id
            .unwrap_or_else(|| format!("{provider}:{}", index + 1));
        let name = self.name.unwrap_or_else(|| id.clone());
        let provider_type = protocol(self.protocol.as_deref().unwrap_or("responses"))?;
        let base_url = expand_env(self.base_url.ok_or("missing base_url")?)?;
        let url = reqwest::Url::parse(&base_url).map_err(|e| format!("invalid base_url: {e}"))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err("base_url must be an absolute http(s) URL".into());
        }
        let forward_client_key = self.forward_client_key.unwrap_or(false);
        let api_key = credential(self.api_key, self.api_key_env)?;
        if forward_client_key && api_key.is_some() {
            return Err("forward_client_key cannot be combined with api_key or api_key_env".into());
        }
        let weight = self.weight.unwrap_or(1);
        if weight < 0 {
            return Err("weight must not be negative".into());
        }
        let mut extra_headers = self.extra_headers;
        if let Some(headers) = &mut extra_headers {
            for value in headers.values_mut() {
                *value = expand_env(std::mem::take(value))?;
            }
            validate_channel_extra_headers(&name, headers)?;
        }
        let model_overrides = self.model_overrides.unwrap_or_default();
        validate_channel_policies(index, provider_type, self.responses, &model_overrides)
            .map_err(|(field, message)| format!("{field}: {message}"))?;
        let chat_dialect = match (provider_type, self.chat_dialect) {
            (MonoizeProviderType::ChatCompletion, dialect) => {
                Some(dialect.unwrap_or(ChatDialect::Generic))
            }
            (_, None) => None,
            _ => return Err("chat_dialect requires the chat protocol".into()),
        };
        check_intervals(&[
            self.passive_failure_count_threshold.map(u64::from),
            self.passive_window_seconds,
            self.passive_cooldown_seconds,
            self.passive_rate_limit_cooldown_seconds,
            self.active_probe_interval_seconds,
            self.active_probe_success_threshold.map(u64::from),
            self.affinity_idle_ttl_seconds,
        ])?;
        if self
            .affinity_failback_delay_seconds
            .is_some_and(|n| n > i32::MAX as u64)
        {
            return Err("affinity_failback_delay_seconds is too large".into());
        }
        let mut channel = MonoizeChannel {
            id,
            name,
            provider_type,
            base_url,
            api_key: api_key.unwrap_or_default(),
            weight,
            enabled: self.enabled.unwrap_or(true),
            forward_client_key,
            proxy_url: proxy_url(self.proxy_url)?,
            ip_version: self.ip_version,
            extra_headers,
            responses: self.responses,
            chat_dialect,
            model_overrides,
            websocket_supported: self.websocket_supported,
            models: Default::default(),
            wildcard_models: Vec::new(),
            session_affinity_auto: self.session_affinity_auto,
            passive_failure_count_threshold_override: self.passive_failure_count_threshold,
            passive_cooldown_seconds_override: self.passive_cooldown_seconds,
            passive_window_seconds_override: self.passive_window_seconds,
            passive_rate_limit_cooldown_seconds_override: self.passive_rate_limit_cooldown_seconds,
            honor_rate_limit_override: self.honor_rate_limit,
            active_probe_interval_seconds_override: self.active_probe_interval_seconds,
            active_probe_success_threshold_override: self.active_probe_success_threshold,
            active_probe_model_override: self.active_probe_model,
            active_probe_stream_override: self.active_probe_stream,
            affinity_enabled_override: self.affinity_enabled,
            affinity_idle_ttl_seconds_override: self.affinity_idle_ttl_seconds,
            affinity_failback_mode_override: self.affinity_failback_mode,
            affinity_failback_delay_seconds_override: self.affinity_failback_delay_seconds,
            _healthy: None,
            _last_success_at: None,
            _health_status: None,
            _unhealthy_models: None,
            _next_recovery_at: None,
        };
        self.models
            .unwrap_or_else(|| ModelSpec::Names(vec!["*".into()]))
            .populate(&mut channel)?;
        Ok(channel)
    }
}

fn check_intervals(values: &[Option<u64>]) -> Result<(), String> {
    if values
        .iter()
        .flatten()
        .any(|v| !(1..=i32::MAX as u64).contains(v))
    {
        return Err(
            "probe, passive and affinity intervals and thresholds must be between 1 and 2147483647"
                .into(),
        );
    }
    Ok(())
}

impl LiteUpstreamConfig {
    pub(in crate::lite) fn compile(mut self, priority: i32) -> Result<MonoizeProvider, String> {
        let mut discarded_wire = monoize_core::urp::compat::wire::DownstreamWireOptions::default();
        crate::lite::profiles::prepare_policy(
            &mut self.transforms,
            &mut self.media_policy,
            &mut discarded_wire,
            &mut self.capability_overrides,
        )?;
        if !discarded_wire.is_empty() {
            return Err("downstream wire transforms are not allowed on [[upstreams]]".into());
        }
        validate_forwarding(&self.forwarding)?;
        check_intervals(&[
            self.active_probe_interval_seconds,
            self.active_probe_success_threshold.map(u64::from),
        ])?;
        if self.channel_max_retries == Some(i32::MAX) {
            return Err("channel_max_retries is too large".into());
        }
        if self.channel_retry_interval_ms.is_some_and(|v| v < 0) {
            return Err("channel_retry_interval_ms must not be negative".into());
        }
        if self.media_policy.has_output_rules() {
            return Err(
                "output media policies (compress_output, resolve_output_urls) are not allowed on [[upstreams]]"
                    .into(),
            );
        }
        let channels = match self.channels {
            None => vec![self.channel.compile(&self.id, 0)?],
            Some(channels) => channels
                .into_iter()
                .enumerate()
                .map(|(index, mut channel)| {
                    channel.inherit(&self.channel);
                    channel.compile(&self.id, index)
                })
                .collect::<Result<_, _>>()?,
        };
        if channels.is_empty() {
            return Err("channels must not be empty".into());
        }
        let now = Timestamp::now();
        Ok(MonoizeProvider {
            name: self.name.unwrap_or_else(|| self.id.clone()),
            id: self.id,
            channels,
            priority,
            enabled: self.enabled.unwrap_or(true),
            group_ids: vec!["lite".into()],
            max_retries: self.max_retries.unwrap_or(-1),
            channel_max_retries: self.channel_max_retries.unwrap_or(0),
            channel_retry_interval_ms: self.channel_retry_interval_ms.unwrap_or_default(),
            circuit_breaker_enabled: self.circuit_breaker_enabled.unwrap_or(true),
            per_model_circuit_break: self.per_model_circuit_break.unwrap_or_default(),
            transforms: self.transforms,
            media_policy: self.media_policy,
            downstream_wire: Default::default(),
            capability_overrides: self.capability_overrides,
            honor_rate_limit_override: self.honor_rate_limit,
            active_probe_interval_seconds_override: self.active_probe_interval_seconds,
            active_probe_success_threshold_override: self.active_probe_success_threshold,
            active_probe_model_override: self.active_probe_model,
            active_probe_stream_override: self.active_probe_stream,
            request_timeout_ms_override: self.request_timeout_ms,
            forwarding: self.forwarding,
            allow_free_when_unpriced_override: None,
            allow_free_when_missing_usage_override: None,
            created_at: now,
            updated_at: now,
        })
    }
}

pub(in crate::lite) fn compile_providers(
    upstreams: Vec<LiteUpstreamConfig>,
) -> Result<Vec<MonoizeProvider>, String> {
    let mut providers = Vec::with_capacity(upstreams.len());
    for (index, upstream) in upstreams.into_iter().enumerate() {
        let id = upstream.id.clone();
        providers.push(
            upstream
                .compile(index as i32)
                .map_err(|e| format!("upstream '{id}': {e}"))?,
        );
    }
    let mut ids = HashSet::new();
    let mut channels = HashSet::new();
    for provider in &providers {
        if provider.id.trim().is_empty() || !ids.insert(&provider.id) {
            return Err(format!("empty or duplicate upstream id '{}'", provider.id));
        }
        for channel in &provider.channels {
            if channel.id.trim().is_empty() || !channels.insert(&channel.id) {
                return Err(format!("empty or duplicate channel id '{}'", channel.id));
            }
        }
    }
    Ok(providers)
}
