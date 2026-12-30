mod upstreams;
use super::auth::{CompiledLiteInbound, LiteInboundConfig};
use super::cli::LiteRunArgs;
use super::profiles::{LitePolicy, LiteProfileConfig};
use crate::secrets::Secrets;
use jiff::Timestamp;
use monoize_core::egress::IpVersion;
use monoize_core::monoize_routing::{
    ChannelModelOverride, DisconnectMode, Forwarding, MonoizeChannel, MonoizeModelEntry,
    MonoizeProvider, MonoizeProviderType, MonoizeRuntimeConfig, ResponsesOptions,
    validate_channel_policies, validate_forwarding,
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
use upstreams::LiteChannelConfig;
pub(super) use upstreams::exact_models;
pub(super) use upstreams::{LiteUpstreamConfig, compile_providers, ordered_pairs};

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
    pub(crate) secrets: std::sync::Arc<Secrets>,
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
    pub(crate) proxy_url: Option<String>,
    pub(crate) models_dev: Option<bool>,
    pub(crate) check_updates: Option<bool>,
    request_timeout_ms: Option<u64>,
    stream_idle_timeout_ms: Option<u64>,
    metrics_path: Option<String>,
    mask_sensitive_info: Option<bool>,
    disconnect_mode: Option<DisconnectMode>,
    pub inbound: LiteInboundConfig,
    pub ssrf: LiteSsrfConfig,
    pub upstreams: Vec<LiteUpstreamConfig>,
    pub profiles: BTreeMap<String, LiteProfileConfig>,
    #[serde(flatten)]
    pub policy: LitePolicy,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct LiteSsrfConfig {
    pub enabled: Option<bool>,
    pub allowlist: Vec<String>,
}

fn size<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected a byte count or a size such as 512MiB")]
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

// Serde buffers flattened fields and reports their enclosing table. Replay just
// that table's fields against the flattened types to recover the original span.
fn flattened_field(
    item: &toml_edit::Item,
    source: &str,
    offset: usize,
    reason: &str,
) -> Option<usize> {
    if let Some(tables) = item.as_array_of_tables() {
        return (0..tables.len()).find_map(|i| flattened_field(&item[i], source, offset, reason));
    }
    let table = item.as_table_like()?;
    let here = item.span().map_or(0, |r| r.start) == offset;
    for (name, value) in table.iter() {
        if let Some(found) = flattened_field(value, source, offset, reason) {
            return Some(found);
        }
        if !here || !value.is_value() {
            continue;
        }
        let start = table.key(name)?.span()?.start;
        let field = &source[start..value.span()?.end];
        let error = toml::from_str::<LiteChannelConfig>(field)
            .err()
            .filter(|e| e.message() == reason)
            .or_else(|| {
                toml::from_str::<LitePolicy>(field)
                    .err()
                    .filter(|e| e.message() == reason)
            });
        if let Some(e) = error {
            return Some(start + e.span()?.start);
        }
    }
    None
}

pub(super) fn toml_error(source: &str, offset: usize, message: &str) -> String {
    // The source line and Serde's quoted actual value can both contain secrets.
    let prefix = &source[..offset];
    let line = prefix.bytes().filter(|b| *b == b'\n').count() + 1;
    let column = prefix.rsplit('\n').next().unwrap().chars().count() + 1;
    let reason = if let Some((issue, expected)) = message.rsplit_once(", expected ") {
        let issue = issue.split(['"', '\'', '\x60']).next().unwrap().trim_end();
        format!("{issue}, expected {expected}")
    } else {
        message
            .split(['"', '\'', '\x60'])
            .next()
            .unwrap()
            .trim_end()
            .to_owned()
    };
    format!("invalid Lite TOML at {line}:{column}: {reason}")
}

impl LiteConfig {
    pub(super) fn resource_options(&self) -> Result<Options, String> {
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
        // Zero means use the server's default for these size limits.
        macro_rules! apply_sizes {
            ($($field:ident),+ $(,)?) => {$(
                if self.$field != 0 {options.$field = self.$field;}
            )+};
        }
        apply_sizes!(
            responses_ws_message_max_bytes,
            responses_ws_prefix_index_max_bytes,
            responses_ws_shared_queue_max_bytes,
            image_transform_cache_max_bytes,
            payload_memory_threshold_bytes,
            payload_spool_max_bytes,
            response_history_max_bytes,
            image_transform_max_encoded_bytes,
            image_transform_max_decoded_bytes,
        );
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
        toml::from_str(source).map_err(|e: toml::de::Error| {
            let offset = e.span().map_or(0, |s| s.start);
            let offset = toml_edit::Document::parse(source)
                .ok()
                .and_then(|doc| flattened_field(doc.as_item(), source, offset, e.message()))
                .unwrap_or(offset);
            toml_error(source, offset, e.message())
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
        let listen = self.listen.unwrap_or_else(|| DEFAULT_LISTEN.into());
        let address: SocketAddr = listen.parse().map_err(|_| "listen must be an IP:port")?;
        if self.upstreams.is_empty() && args.is_some() {
            return Err("configure at least one [[upstreams]] entry".into());
        }
        let codex_model_ids = self.policy.codex_models.take().unwrap_or_else(|| {
            exact_models(
                &self.upstreams,
                self.policy.advertise_models.as_deref().unwrap_or_default(),
            )
        });
        let mut providers = compile_providers(self.upstreams)?;
        let mut secrets = Secrets::default();
        for provider in &mut providers {
            for channel in &mut provider.channels {
                secrets
                    .resolve(channel)
                    .map_err(|e| format!("upstream '{}': {e}", provider.id))?;
            }
        }
        let mut inbound = self.inbound.compile(address.ip(), &providers)?;
        let metrics_path = self.metrics_path.unwrap_or_else(|| "/metrics".into());
        monoize_core::runtime_settings::validate_metrics_path(&metrics_path)?;
        let mut policy = self.policy;
        policy.validate()?;
        let runtime_config = MonoizeRuntimeConfig {
            request_timeout_ms: self.request_timeout_ms.unwrap_or(DEFAULT_REQUEST_MS),
            stream_idle_timeout_ms: self.stream_idle_timeout_ms.unwrap_or(DEFAULT_IDLE_MS),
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
            codex_model_ids,
            ..Default::default()
        };
        let proxy_url = proxy_url(self.proxy_url, &mut secrets)?;
        for secret in &inbound.secrets {
            secrets.add(secret);
        }
        secrets.finish();
        std::sync::Arc::get_mut(&mut inbound.keys)
            .unwrap()
            .redact_names(&secrets);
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
            secrets: std::sync::Arc::new(secrets),
        })
    }
}

pub(super) const DEFAULT_REQUEST_MS: u64 = 300_000;
pub(super) const DEFAULT_IDLE_MS: u64 = 120_000;
pub(super) const DEFAULT_LISTEN: &str = "127.0.0.1:40550";

fn validate_variable(name: &str) -> Result<(), String> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err("invalid environment variable name".into());
    }
    Ok(())
}

fn variable(name: &str, fallback: Option<&str>) -> Result<String, String> {
    validate_variable(name)?;
    match std::env::var(name) {
        Ok(value) if !value.is_empty() || fallback.is_none() => Ok(value),
        Ok(_) | Err(std::env::VarError::NotPresent) => fallback
            .map(str::to_owned)
            .ok_or_else(|| format!("environment variable {name} is not set")),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!("{name} is not valid UTF-8")),
    }
}

pub(super) fn expand_env(value: String) -> Result<String, String> {
    expand(value, &mut Secrets::default())
}

pub(super) fn expand(value: String, secrets: &mut Secrets) -> Result<String, String> {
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
        let part = variable(name, fallback)?;
        secrets.add(&part);
        result.push_str(&part);
        rest = suffix;
    }
    result.push_str(rest);
    Ok(result)
}

pub(super) fn credential(
    key: Option<String>,
    env: Option<String>,
) -> Result<Option<String>, String> {
    credential_text(key, env)?.map(expand_env).transpose()
}

// Keep the reference in the editor. Only forwarding and explicit probes resolve it.
fn credential_text(key: Option<String>, env: Option<String>) -> Result<Option<String>, String> {
    match (key, env) {
        (Some(_), Some(_)) => Err("choose either an inline key or its _env field".into()),
        (key, None) => Ok(key),
        (None, Some(name)) if name.contains("${") => Ok(Some(name)),
        (None, Some(name)) => {
            validate_variable(&name)?;
            Ok(Some(format!("${{{name}}}")))
        }
    }
}

pub(super) fn proxy_url(
    raw: Option<String>,
    secrets: &mut Secrets,
) -> Result<Option<String>, String> {
    let proxy = raw
        .map(|url| expand(url, secrets))
        .transpose()?
        .filter(|url| !url.is_empty());
    if let Some(url) = &proxy {
        monoize_core::http_clients::parse_channel_proxy_url(url)
            .map_err(|e| format!("proxy_url {e}"))?;
    }
    Ok(proxy)
}
