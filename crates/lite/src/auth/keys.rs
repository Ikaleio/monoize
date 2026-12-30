use super::{LiteInboundConfig, digest};
use crate::{config::credential, profiles::prepare_policy, secrets::Secrets};
use jiff::Timestamp;
use monoize_core::{
    api_keys::{ApiKeyCreatedResponse, ApiKeyResponse, validate_api_key_policies},
    auth::AuthResult,
    media::MediaPolicy,
    monoize_routing::{
        ResponsesWsMode,
        redirects::{ModelRedirectRule, compile_model_redirects},
    },
    timestamps,
    transforms::TransformRuleConfig,
    urp::compat::wire::DownstreamWireOptions,
};
use serde::{Deserialize, Deserializer};
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicI64, Ordering},
    },
};

fn instant<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Timestamp>, D::Error> {
    timestamps::parse(&String::deserialize(d)?)
        .map(Some)
        .map_err(|_| serde::de::Error::custom("expected an RFC3339 timestamp"))
}

fn enabled() -> bool {
    true
}

#[derive(Clone, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct KeyConfig {
    pub key: Option<String>,
    pub key_env: Option<String>,
    pub name: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(deserialize_with = "instant")]
    pub created_at: Option<Timestamp>,
    #[serde(deserialize_with = "instant")]
    pub expires_at: Option<Timestamp>,
    #[serde(deserialize_with = "crate::profiles::deserialize_redirects")]
    pub redirects: Vec<ModelRedirectRule>,
    pub allowed_models: Vec<String>,
    pub ip_whitelist: Vec<String>,
    pub media_policy: MediaPolicy,
    pub downstream_wire: DownstreamWireOptions,
    pub transforms: Vec<TransformRuleConfig>,
    pub reasoning_envelope: Option<bool>,
    pub portable_reasoning: bool,
    pub responses_ws_mode: Option<ResponsesWsMode>,
}

impl KeyConfig {
    // Hash the reference, not the environment's secret. Rotation and reordering
    // must not change the identity shown in the console or request history.
    pub fn id(&self) -> String {
        match &self.key_env {
            Some(name) => digest("monoize-lite-env:", name),
            None => digest("monoize-lite-key:", self.key.as_deref().unwrap()),
        }
    }

    fn variable(&self) -> Option<&str> {
        let source = self.key_env.as_deref().or(self.key.as_deref())?;
        match source.split_once("${") {
            Some((_, expr)) => expr.split([':', '}']).next(),
            None => self.key_env.as_deref(),
        }
    }

    pub(super) fn compile(
        &mut self,
        id: Option<String>,
        reasoning: bool,
        ws_mode: ResponsesWsMode,
    ) -> Result<AuthResult, String> {
        for entry in &self.ip_whitelist {
            if entry.parse::<IpAddr>().is_err() && entry.parse::<ipnet::IpNet>().is_err() {
                return Err("invalid ip_whitelist entry".into());
            }
        }
        let mut caps = Vec::new();
        prepare_policy(
            &mut self.transforms,
            &mut self.media_policy,
            &mut self.downstream_wire,
            &mut caps,
        )?;
        validate_api_key_policies(Some(&self.media_policy), &caps)?;
        Ok(AuthResult {
            tenant_id: id
                .as_ref()
                .map_or_else(|| "lite:local".into(), |id| format!("lite:key:{id}")),
            api_key_id: id,
            api_key_name: (!self.name.is_empty()).then(|| self.name.clone()),
            user_id: None,
            username: None,
            internal_source: None,
            pinned_channel_id: None,
            client_session_ids: Vec::new(),
            requested_model: None,
            max_multiplier: None,
            effective_groups: None,
            model_limits: self.allowed_models.clone(),
            plan_model_limits: Vec::new(),
            ip_whitelist: self.ip_whitelist.clone(),
            sub_account_enabled: false,
            model_redirects: compile_model_redirects(&self.redirects)?,
            transforms: self.transforms.clone(),
            media_policy: self.media_policy.clone(),
            downstream_wire: self.downstream_wire.clone(),
            reasoning_envelope_enabled: self.reasoning_envelope.unwrap_or(reasoning),
            portable_reasoning: self.portable_reasoning,
            responses_ws_mode: self.responses_ws_mode.unwrap_or(ws_mode),
            request_capture_mode: Default::default(),
            request_capture_retention: Default::default(),
            passthrough_api_key: None,
        })
    }
}

pub(crate) struct Key {
    pub config: Arc<KeyConfig>,
    pub(crate) auth: AuthResult,
    last_used: OnceLock<Arc<AtomicI64>>,
}

impl Key {
    pub fn id(&self) -> &str {
        self.auth.api_key_id.as_deref().unwrap()
    }

    pub(crate) fn active(&self) -> bool {
        self.config.enabled
            && self
                .config
                .expires_at
                .is_none_or(|at| at >= Timestamp::now())
    }

    pub(super) fn authenticate(&self) -> Option<AuthResult> {
        if !self.active() {
            return None;
        }
        if let Some(last) = self.last_used.get() {
            last.fetch_max(Timestamp::now().as_millisecond(), Ordering::Relaxed);
        }
        Some(self.auth.clone())
    }

    pub fn created(&self) -> ApiKeyCreatedResponse {
        let c = &self.config;
        let key = c
            .key
            .as_deref()
            .filter(|_| c.variable().is_none())
            .unwrap_or_default();
        ApiKeyCreatedResponse {
            id: self.id().into(),
            name: c.name.clone(),
            key: key.into(),
            key_prefix: key.chars().take(12).collect(),
            created_at: c.created_at.map(timestamps::rfc3339).unwrap_or_default(),
            expires_at: c.expires_at.map(timestamps::rfc3339),
            sub_account_enabled: false,
            sub_account_balance_nano_usd: "0".into(),
            sub_account_balance_usd: "0".into(),
            model_limits: c.allowed_models.clone(),
            ip_whitelist: c.ip_whitelist.clone(),
            group_routing_mode: Default::default(),
            group_ids: Vec::new(),
            max_multiplier: None,
            transforms: c.transforms.clone(),
            media_policy: c.media_policy.clone(),
            downstream_wire: c.downstream_wire.clone(),
            capability_overrides: Vec::new(),
            model_redirects: c.redirects.clone(),
            reasoning_envelope_enabled: self.auth.reasoning_envelope_enabled,
            request_capture_mode: Default::default(),
            request_capture_retention: Default::default(),
            responses_ws_mode: self.auth.responses_ws_mode,
        }
    }

    pub fn response(&self) -> ApiKeyResponse {
        ApiKeyResponse {
            key_data: self.created(),
            enabled: self.config.enabled,
            key_env: self.config.variable().map(str::to_owned),
            last_used_at: self
                .last_used
                .get()
                .map(|v| v.load(Ordering::Relaxed))
                .filter(|ms| *ms != 0)
                .map(|ms| timestamps::rfc3339(Timestamp::from_millisecond(ms).unwrap())),
        }
    }
}

#[derive(Default)]
pub(crate) struct Keys {
    pub rows: Vec<Key>,
    pub short: usize,
    pub require_key: Option<bool>,
    pub reasoning: Option<bool>,
    pub ws_mode: ResponsesWsMode,
    pub(super) lookup: HashMap<[u8; 32], usize>,
}

impl Keys {
    pub(crate) fn redact_names(&mut self, secrets: &Secrets) {
        for row in &mut self.rows {
            if let Some(name) = &mut row.auth.api_key_name {
                secrets.redact(name, None);
            }
        }
    }

    pub fn required(&self) -> bool {
        self.require_key.unwrap_or(!self.rows.is_empty())
    }

    pub fn find(&self, id: &str) -> Option<&Key> {
        self.rows.iter().find(|key| key.id() == id)
    }

    // Edits and reloads must not lose usage recorded concurrently by a worker
    // still holding the previous snapshot. The CLI has no usage reader.
    pub fn inherit_usage(&self, old: &Self) {
        for (digest, &i) in &self.lookup {
            let last = old
                .lookup
                .get(digest)
                .and_then(|&j| old.rows[j].last_used.get());
            self.rows[i]
                .last_used
                .get_or_init(|| last.cloned().unwrap_or_default());
        }
    }

    pub(super) fn compile(
        input: LiteInboundConfig,
        secrets: &mut Vec<String>,
    ) -> Result<Self, String> {
        let short = input.api_keys.len();
        let count = short + input.keys.len();
        let mut rows = Vec::with_capacity(count);
        let mut lookup = HashMap::with_capacity(count);
        let shorthand = input.api_keys.into_iter().map(|key| KeyConfig {
            key: Some(key),
            enabled: true,
            ..Default::default()
        });
        for mut config in shorthand.chain(input.keys) {
            let key = credential(config.key.clone(), config.key_env.clone())?
                .filter(|k| !k.trim().is_empty())
                .ok_or("each inbound key requires a non-empty key or key_env")?;
            if lookup.insert(super::key_digest(&key), rows.len()).is_some() {
                return Err("duplicate inbound key".into());
            }
            let auth = config.compile(
                Some(config.id()),
                input.reasoning_envelope.unwrap_or(true),
                input.responses_ws_mode,
            )?;
            rows.push(Key {
                config: Arc::new(config),
                auth,
                last_used: OnceLock::new(),
            });
            secrets.push(key);
        }
        Ok(Self {
            rows,
            short,
            require_key: input.require_key,
            reasoning: input.reasoning_envelope,
            ws_mode: input.responses_ws_mode,
            lookup,
        })
    }
}
