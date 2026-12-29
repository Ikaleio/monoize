use super::auth::{CompiledLiteInbound, LiteInboundConfig};
use super::cli::LiteRunArgs;
use super::profiles::{LitePolicy, LiteProfileConfig};
use jiff::Timestamp;
use monoize_core::egress::IpVersion;
use monoize_core::monoize_routing::{
    ChannelModelOverride, DisconnectMode, Forwarding, MonoizeChannel, MonoizeModelEntry,
    MonoizeProvider, MonoizeProviderType, MonoizeRuntimeConfig, ResponsesOptions,
    validate_channel_extra_headers, validate_channel_policies, validate_forwarding,
};
use monoize_core::runtime_settings::Options;
use monoize_core::ssrf::SsrfPolicy;
use monoize_core::urp::{
    ChatDialect,
    capabilities::{ModelAliasRule, ModelCapabilityRule},
};
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

pub struct CompiledLiteSnapshot {
    pub listen: String,
    pub active_profile: Option<String>,
    pub options: Options,
    pub watch: bool,
    pub proxy_url: Option<String>,
    pub metrics_path: String,
    pub providers: Vec<MonoizeProvider>,
    pub advertise_models: Vec<String>,
    pub(super) model_list: Option<std::sync::Arc<super::ModelListUpstream>>,
    pub runtime_config: MonoizeRuntimeConfig,
    pub capability_rules: Vec<ModelCapabilityRule>,
    pub model_aliases: Vec<ModelAliasRule>,
    pub inbound: CompiledLiteInbound,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct LiteConfig {
    listen: Option<String>,
    pub active_profile: Option<String>,
    storage: Option<String>,
    #[serde(alias = "memory_limit", deserialize_with = "size")]
    memory_limit_bytes: usize,
    #[serde(alias = "memory_target", deserialize_with = "size")]
    memory_target_bytes: usize,
    #[serde(alias = "memory_low", deserialize_with = "size")]
    memory_low_bytes: usize,
    memory_recovery_secs: Option<usize>,
    #[serde(alias = "payload_memory_threshold", deserialize_with = "size")]
    payload_memory_threshold_bytes: usize,
    #[serde(deserialize_with = "size")]
    payload_spool_max_bytes: usize,
    payload_spool_dir: Option<String>,
    worker_threads: usize,
    max_blocking_threads: usize,
    image_transform_max_concurrency: usize,
    image_transform_threads: usize,
    #[serde(deserialize_with = "size")]
    http_body_max_bytes: usize,
    #[serde(deserialize_with = "size")]
    responses_ws_message_max_bytes: usize,
    #[serde(deserialize_with = "size")]
    responses_ws_prefix_index_max_bytes: usize,
    #[serde(deserialize_with = "size")]
    response_history_max_bytes: usize,
    #[serde(deserialize_with = "size")]
    responses_ws_shared_queue_max_bytes: usize,
    #[serde(deserialize_with = "size")]
    image_transform_cache_max_bytes: usize,
    image_transform_cache_ttl_seconds: Option<usize>,
    #[serde(deserialize_with = "size")]
    image_transform_max_encoded_bytes: usize,
    #[serde(deserialize_with = "size")]
    image_transform_max_decoded_bytes: usize,
    image_transform_max_pixels: Option<usize>,
    cache_dir: Option<PathBuf>,
    watch: Option<bool>,
    proxy_url: Option<String>,
    request_timeout_ms: Option<u64>,
    stream_idle_timeout_ms: Option<u64>,
    metrics_path: Option<String>,
    mask_sensitive_info: Option<bool>,
    disconnect_mode: Option<DisconnectMode>,
    inbound: LiteInboundConfig,
    ssrf: LiteSsrfConfig,
    pub upstreams: Vec<LiteUpstreamConfig>,
    pub profiles: BTreeMap<String, LiteProfileConfig>,
    #[serde(flatten)]
    pub policy: LitePolicy,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LiteSsrfConfig {
    enabled: Option<bool>,
    allowlist: Vec<String>,
}

fn size<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Size {
        Bytes(usize),
        Text(String),
    }
    match Size::deserialize(deserializer)? {
        Size::Bytes(n) => Ok(n),
        Size::Text(text) => {
            monoize_core::resources::parse_size(&text).map_err(serde::de::Error::custom)
        }
    }
}

pub fn load_config(args: &LiteRunArgs) -> Result<CompiledLiteSnapshot, String> {
    let source = read_config(&args.config)?;
    LiteConfig::parse(&source)?.compile(Some(args))
}

pub(super) fn read_config(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
}

impl LiteConfig {
    fn resource_options(&self) -> Result<Options, String> {
        let mut options = Options {
            storage: self.storage.clone().unwrap_or_else(|| "auto".into()),
            worker_threads: self.worker_threads,
            max_blocking_threads: self.max_blocking_threads,
            memory_limit_bytes: self.memory_limit_bytes,
            memory_target_bytes: self.memory_target_bytes,
            memory_low_bytes: self.memory_low_bytes,
            http_body_max_bytes: self.http_body_max_bytes,
            payload_spool_dir: self.payload_spool_dir.clone().unwrap_or_default(),
            image_transform_max_concurrency: self.image_transform_max_concurrency,
            image_transform_threads: self.image_transform_threads,
            image_transform_cache_dir: self
                .cache_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            ..Default::default()
        };
        if let Some(ttl) = self.image_transform_cache_ttl_seconds {
            options.image_transform_cache_ttl_seconds = ttl;
        }
        options.memory_recovery_secs = self
            .memory_recovery_secs
            .unwrap_or(options.memory_recovery_secs);
        options.image_transform_max_pixels = self
            .image_transform_max_pixels
            .unwrap_or(options.image_transform_max_pixels);
        for (value, setting) in [
            (
                self.responses_ws_prefix_index_max_bytes,
                &mut options.responses_ws_prefix_index_max_bytes,
            ),
            (
                self.response_history_max_bytes,
                &mut options.response_history_max_bytes,
            ),
            (
                self.responses_ws_shared_queue_max_bytes,
                &mut options.responses_ws_shared_queue_max_bytes,
            ),
            (
                self.image_transform_cache_max_bytes,
                &mut options.image_transform_cache_max_bytes,
            ),
            (
                self.payload_memory_threshold_bytes,
                &mut options.payload_memory_threshold_bytes,
            ),
            (
                self.payload_spool_max_bytes,
                &mut options.payload_spool_max_bytes,
            ),
            (
                self.responses_ws_message_max_bytes,
                &mut options.responses_ws_message_max_bytes,
            ),
            (
                self.image_transform_max_encoded_bytes,
                &mut options.image_transform_max_encoded_bytes,
            ),
            (
                self.image_transform_max_decoded_bytes,
                &mut options.image_transform_max_decoded_bytes,
            ),
        ] {
            if value > 0 {
                *setting = value;
            }
        }
        options.responses_ws_queue_max_bytes = options
            .responses_ws_queue_max_bytes
            .min(options.responses_ws_shared_queue_max_bytes)
            .max(options.responses_ws_message_max_bytes);
        options.response_history_max_entry_bytes = options
            .response_history_max_entry_bytes
            .min(options.response_history_max_bytes);
        options.image_transform_cache_max_entry_bytes = options
            .image_transform_cache_max_entry_bytes
            .min(options.image_transform_cache_max_bytes);
        options.validate()?;
        Ok(options)
    }

    pub fn parse(source: &str) -> Result<Self, String> {
        toml::from_str(source).map_err(|error| {
            // Do not print the TOML source line: it may contain credentials.
            let offset = error.span().map_or(0, |span| span.start).min(source.len());
            let prefix = &source[..offset];
            let line = prefix.as_bytes().iter().filter(|&&b| b == b'\n').count() + 1;
            let col = prefix
                .rsplit_once('\n')
                .map_or(prefix, |(_, tail)| tail)
                .chars()
                .count()
                + 1;
            format!("invalid Lite TOML at {line}:{col}: {}", error.message())
        })
    }

    pub fn compile(mut self, args: Option<&LiteRunArgs>) -> Result<CompiledLiteSnapshot, String> {
        if let Some(args) = args {
            self.listen = args.listen.clone().or(self.listen);
            self.active_profile = args.profile.clone().or(self.active_profile);
            self.storage = args.storage.clone().or(self.storage);
            self.inbound.allow_public_no_auth |= args.allow_public_no_auth;
            if args.no_watch {
                self.watch = Some(false);
            }
        }
        let options = self.resource_options()?;
        let active_profile = self.active_profile.clone();
        self.apply_profile()?;
        let listen = self.listen.unwrap_or_else(|| "127.0.0.1:40550".into());
        let address: SocketAddr = listen.parse().map_err(|_| "listen must be an IP:port")?;
        let providers = compile_providers(self.upstreams)?;
        let inbound = self.inbound.compile(address.ip(), &providers)?;
        let metrics_path = self.metrics_path.unwrap_or_else(|| "/metrics".into());
        monoize_core::runtime_settings::validate_metrics_path(&metrics_path)?;
        let mut policy = self.policy;
        policy.validate()?;
        let runtime_config = MonoizeRuntimeConfig {
            request_timeout_ms: self.request_timeout_ms.unwrap_or(300_000),
            stream_idle_timeout_ms: self.stream_idle_timeout_ms.unwrap_or(120_000),
            // Lite charges nobody, so nothing is gained by reading on for the exact usage.
            disconnect_mode: self.disconnect_mode.unwrap_or(DisconnectMode::Immediate),
            allow_free_when_unpriced: true,
            allow_free_when_missing_usage: true,
            mask_sensitive_info: self.mask_sensitive_info.unwrap_or(true),
            ssrf_policy: SsrfPolicy::compile(
                self.ssrf.enabled.unwrap_or(true),
                &self.ssrf.allowlist,
            )?,
            compiled_global_model_redirects:
                monoize_core::monoize_routing::redirects::compile_model_redirects(
                    &policy.redirects,
                )?,
            global_model_redirects: policy.redirects,
            global_media_policy: policy.media_policy.unwrap_or_default(),
            global_downstream_wire: policy.downstream_wire.unwrap_or_default(),
            global_capability_overrides: policy.capability_overrides,
            global_transforms: policy.transforms,
            codex_model_ids: policy.codex_models.unwrap_or_default(),
            ..Default::default()
        };
        let proxy_url = proxy_url(self.proxy_url)?;
        let model_list = super::ModelListUpstream::compile(
            &providers,
            &runtime_config,
            proxy_url.as_deref(),
            policy.advertise_models.is_some(),
        )?;
        Ok(CompiledLiteSnapshot {
            listen,
            active_profile,
            options,
            watch: self.watch.unwrap_or(true),
            proxy_url,
            model_list,
            metrics_path,
            providers,
            advertise_models: policy.advertise_models.unwrap_or_default(),
            runtime_config,
            capability_rules: policy.capability_rules.unwrap_or_default(),
            model_aliases: policy.model_aliases.unwrap_or_default(),
            inbound,
        })
    }
}

fn variable(name: &str, fallback: Option<&str>) -> Result<String, String> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err("invalid environment variable name".into());
    }
    match std::env::var(name) {
        Ok(value) if !value.is_empty() || fallback.is_none() => Ok(value),
        Ok(_) | Err(std::env::VarError::NotPresent) => fallback
            .map(str::to_owned)
            .ok_or_else(|| format!("environment variable {name} is not set")),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!("{name} is not valid UTF-8")),
    }
}

pub(super) fn expand_env(value: String) -> Result<String, String> {
    if !value.contains("${") {
        return Ok(value);
    }
    let mut result = String::with_capacity(value.len());
    let mut rest = value.as_str();
    while let Some((prefix, after)) = rest.split_once("${") {
        result.push_str(prefix);
        let (expr, suffix) = after
            .split_once('}')
            .ok_or("unterminated ${...} expression")?;
        let (name, fallback) = expr
            .split_once(":-")
            .map_or((expr, None), |(k, v)| (k, Some(v)));
        result.push_str(&variable(name, fallback)?);
        rest = suffix;
    }
    result.push_str(rest);
    Ok(result)
}

pub(super) fn credential(
    key: Option<String>,
    env: Option<String>,
) -> Result<Option<String>, String> {
    match (key, env) {
        (Some(_), Some(_)) => Err("choose either an inline key or its _env field".into()),
        (Some(value), None) => expand_env(value).map(Some),
        (None, Some(name)) if name.contains("${") => expand_env(name).map(Some),
        (None, Some(name)) => variable(&name, None).map(Some),
        (None, None) => Ok(None),
    }
}

fn proxy_url(raw: Option<String>) -> Result<Option<String>, String> {
    let proxy = raw
        .map(expand_env)
        .transpose()?
        .filter(|url| !url.is_empty());
    if let Some(url) = &proxy {
        monoize_core::http_clients::parse_channel_proxy_url(url)
            .map_err(|e| format!("proxy_url {e}"))?;
    }
    Ok(proxy)
}

#[derive(Deserialize)]
pub(super) struct LiteUpstreamConfig {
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
    channels: Option<Vec<LiteChannelConfig>>,
    #[serde(flatten)]
    channel: LiteChannelConfig,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LiteChannelConfig {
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
    weight: Option<i32>,
}

#[derive(Clone, Deserialize)]
#[serde(untagged)]
enum ModelSpec {
    Names(Vec<String>),
    Mapping(toml::Table),
}

pub(super) fn ordered_pairs(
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

fn protocol(raw: &str) -> Result<MonoizeProviderType, String> {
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
        let mut channel = MonoizeChannel {
            id,
            name,
            provider_type,
            base_url,
            api_key: api_key.unwrap_or_default(),
            weight,
            enabled: true,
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
            session_affinity_auto: None,
            passive_failure_count_threshold_override: None,
            passive_cooldown_seconds_override: None,
            passive_window_seconds_override: None,
            passive_rate_limit_cooldown_seconds_override: None,
            honor_rate_limit_override: None,
            active_probe_interval_seconds_override: None,
            active_probe_success_threshold_override: None,
            active_probe_model_override: None,
            active_probe_stream_override: None,
            affinity_enabled_override: None,
            affinity_idle_ttl_seconds_override: None,
            affinity_failback_mode_override: None,
            affinity_failback_delay_seconds_override: None,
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

impl LiteUpstreamConfig {
    fn compile(mut self, priority: i32) -> Result<MonoizeProvider, String> {
        let mut discarded_wire = monoize_core::urp::compat::wire::DownstreamWireOptions::default();
        super::profiles::prepare_policy(
            &mut self.transforms,
            &mut self.media_policy,
            &mut discarded_wire,
            &mut self.capability_overrides,
        )?;
        if !discarded_wire.is_empty() {
            return Err("downstream wire transforms are not allowed on [[upstreams]]".into());
        }
        validate_forwarding(&self.forwarding)?;
        let has_output_media = self.media_policy.compress_output.is_some()
            || self.media_policy.resolve_output_urls.is_some()
            || self
                .media_policy
                .model_overrides
                .iter()
                .any(|o| o.compress_output.is_some() || o.resolve_output_urls.is_some());
        if has_output_media {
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
            enabled: true,
            group_ids: vec!["lite".into()],
            max_retries: -1,
            channel_max_retries: 0,
            channel_retry_interval_ms: 0,
            circuit_breaker_enabled: true,
            per_model_circuit_break: false,
            transforms: self.transforms,
            media_policy: self.media_policy,
            downstream_wire: Default::default(),
            capability_overrides: self.capability_overrides,
            honor_rate_limit_override: None,
            active_probe_interval_seconds_override: None,
            active_probe_success_threshold_override: None,
            active_probe_model_override: None,
            active_probe_stream_override: None,
            request_timeout_ms_override: self.request_timeout_ms,
            forwarding: self.forwarding,
            allow_free_when_unpriced_override: None,
            allow_free_when_missing_usage_override: None,
            created_at: now,
            updated_at: now,
        })
    }
}

fn compile_providers(upstreams: Vec<LiteUpstreamConfig>) -> Result<Vec<MonoizeProvider>, String> {
    if upstreams.is_empty() {
        return Err("configure at least one [[upstreams]] entry".into());
    }
    let mut providers = Vec::with_capacity(upstreams.len());
    for (index, upstream) in upstreams.into_iter().enumerate() {
        providers.push(
            upstream
                .compile(index as i32)
                .map_err(|e| format!("upstreams[{index}]: {e}"))?,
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
