use super::{array_items, invalid, settings::Settings, string_field};
use crate::edit::Error;
use crate::{
    CompiledLiteSnapshot,
    config::{DEFAULT_LISTEN, LiteConfig, compile_providers},
    listener::Access,
};
use jiff::{SignedDuration, Timestamp};
use monoize_control::{Health, Profile, Service};
use monoize_core::monoize_routing::MonoizeProvider;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path, sync::Arc};
use toml_edit::{Item, Table, Value};

pub(crate) struct Prepared {
    pub view: View,
    pub snapshot: Option<CompiledLiteSnapshot>,
}

#[derive(Clone)]
pub(crate) struct View {
    pub service: Service,
    pub profiles: Vec<Profile>,
    pub providers: Vec<MonoizeProvider>,
    pub settings: Settings,
    pub keys: Arc<crate::auth::keys::Keys>,
    pub secrets: Arc<crate::secrets::Secrets>,
    pub access: Option<Arc<Access>>,
    pub gateway: Option<monoize_core::gateway::Gateway>,
    pub proxy: Option<String>,
    pub models_dev: bool,
    fingerprints: HashMap<String, [u8; 32]>,
    anonymous: HashMap<String, Vec<Option<[u8; 32]>>>,
}

impl View {
    pub fn provider(&self, id: &str) -> Result<&MonoizeProvider, Error> {
        self.providers
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| super::missing("Provider", id))
    }

    pub fn versions(&mut self, previous: &Self) {
        self.keys.inherit_usage(&previous.keys);
        let next = previous
            .providers
            .iter()
            .map(|p| p.updated_at)
            .max()
            .map_or_else(Timestamp::now, |t| {
                Timestamp::now().max(t + SignedDuration::from_millis(1))
            });
        // The console assigns a reorder response's single timestamp to all rows.
        let reordered = self.providers.len() == previous.providers.len()
            && self.providers.iter().any(|p| {
                previous
                    .provider(&p.id)
                    .is_ok_and(|old| p.priority != old.priority)
            });
        for p in &mut self.providers {
            p.updated_at = next;
            if let Ok(old) = previous.provider(&p.id) {
                p.created_at = old.created_at;
                if let (Some(now), Some(prior)) =
                    (self.anonymous.get(&p.id), previous.anonymous.get(&p.id))
                {
                    keep_anonymous_ids(p, old, now, prior);
                }
                if !reordered
                    && old.priority == p.priority
                    && previous.fingerprints.get(&p.id) == self.fingerprints.get(&p.id)
                {
                    p.updated_at = old.updated_at;
                }
            }
        }
    }
}

// Legacy arrays need not have IDs. Match unchanged anonymous rows first,
// then give an edited row its old slot. Explicit IDs always belong to the file.
fn keep_anonymous_ids(
    current: &mut MonoizeProvider,
    previous: &MonoizeProvider,
    now: &[Option<[u8; 32]>],
    old: &[Option<[u8; 32]>],
) {
    if old.is_empty()
        || old.len() != now.len()
        || old.iter().zip(now).any(|(a, b)| a.is_some() != b.is_some())
    {
        return;
    }
    let mut used = vec![false; old.len()];
    let mut slots = vec![None; now.len()];
    for (i, hash) in now.iter().enumerate() {
        if hash.is_none() {
            continue;
        }
        if let Some(j) = old
            .iter()
            .enumerate()
            .position(|(j, h)| !used[j] && h == hash)
        {
            slots[i] = Some(j);
            used[j] = true;
        }
    }
    for (i, channel) in current.channels.iter_mut().enumerate() {
        if now[i].is_none() {
            continue;
        }
        let Some(slot) = slots[i].or_else(|| (!used[i]).then_some(i)).or_else(|| {
            old.iter()
                .enumerate()
                .position(|(j, h)| h.is_some() && !used[j])
        }) else {
            return;
        };
        used[slot] = true;
        let id = &previous.channels[slot].id;
        if channel.name == channel.id {
            channel.name.clone_from(id);
        }
        channel.id.clone_from(id);
    }
}

// A Table's Display omits all child tables, including channel credentials.
fn fingerprint(item: &Item) -> [u8; 32] {
    let text = match item.as_table() {
        Some(table) => toml_edit::DocumentMut::from(table.clone()).to_string(),
        None => item.to_string(),
    };
    Sha256::digest(text).into()
}

pub(super) fn revision(source: Option<&str>) -> String {
    source.map_or_else(
        || "missing".into(),
        |text| hex::encode(Sha256::digest(text.as_bytes())),
    )
}

impl Prepared {
    pub(crate) fn new(path: &Path, source: Option<&str>) -> Self {
        Self {
            view: View {
                service: Service {
                    version: env!("CARGO_PKG_VERSION").into(),
                    executable: std::env::current_exe().ok(),
                    config_path: path.to_owned(),
                    revision: revision(source),
                    health: Health::NeedsUpstream,
                    listen: DEFAULT_LISTEN.into(),
                    serving: None,
                    restart_required: false,
                    draining: false,
                    active_profile: None,
                    models: Vec::new(),
                },
                profiles: Vec::new(),
                providers: Vec::new(),
                settings: Settings::default(),
                keys: Arc::default(),
                secrets: Arc::default(),
                access: None,
                gateway: None,
                proxy: None,
                models_dev: false,
                fingerprints: HashMap::new(),
                anonymous: HashMap::new(),
            },
            snapshot: None,
        }
    }

    pub(super) fn compile(&mut self, source: &str) -> Result<(), Error> {
        let doc = super::document(source)?.into_mut();
        let view = &mut self.view;
        let state = &mut view.service;
        if let Some(listen) = doc.get("listen").and_then(Item::as_str) {
            state.listen = listen.into();
        }
        state.active_profile = doc
            .get("active_profile")
            .and_then(Item::as_str)
            .map(str::to_owned);
        view.profiles = profiles(doc.as_table());
        let config = LiteConfig::parse(source).map_err(invalid)?;
        let allowlist = config.ssrf.allowlist.clone();
        let snapshot = config.compile(None).map_err(invalid)?;
        if !snapshot.providers.is_empty() {
            state.health = Health::Running;
        }
        let profile = state
            .active_profile
            .as_ref()
            .and_then(|name| doc.get("profiles")?.get(name));
        let entries = profile
            .and_then(|t| t.get("upstreams"))
            .or_else(|| doc.get("upstreams"));
        for entry in array_items(entries) {
            if let Some(id) = string_field(entry, "id") {
                view.fingerprints.insert(id.into(), fingerprint(entry));
                if let Some(list) = entry.get("channels") {
                    let ids: Vec<_> = array_items(Some(list))
                        .map(|item| item.get("id").is_none().then(|| fingerprint(item)))
                        .collect();
                    if ids.iter().any(Option::is_some) {
                        view.anonymous.insert(id.into(), ids);
                    }
                }
            }
        }
        view.settings = Settings::new(&snapshot.runtime_config, allowlist);
        view.keys = snapshot.inbound.keys.clone();
        view.secrets = snapshot.secrets.clone();
        self.snapshot = Some(snapshot);
        // Only the selected routes need a usable environment. Project the
        // literal input for editing, including unselected providers.
        let mut raw = LiteConfig::parse(source).map_err(invalid)?;
        view.proxy = raw.proxy_url.take();
        view.models_dev = raw.models_dev.unwrap_or(true);
        if let Some(active) = profile {
            view.settings.global(&raw);
            if active.get("upstreams").is_some() {
                raw.apply_profile().map_err(invalid)?;
            } else if let Some(ids) = active.get("use_upstreams").and_then(Item::as_array) {
                let order: HashMap<_, _> = ids
                    .iter()
                    .filter_map(Value::as_str)
                    .enumerate()
                    .map(|(i, id)| (id, i))
                    .collect();
                raw.upstreams
                    .sort_by_key(|u| order.get(u.id.as_str()).copied().unwrap_or(usize::MAX));
            }
        }
        view.providers = compile_providers(raw.upstreams).map_err(invalid)?;
        // The dialog edits exact and wildcard names in one map.
        for channel in view.providers.iter_mut().flat_map(|p| &mut p.channels) {
            channel.models.extend(channel.wildcard_models.drain(..));
        }
        Ok(())
    }
}

pub(crate) fn profiles(doc: &Table) -> Vec<Profile> {
    let Some(profiles) = doc.get("profiles").and_then(Item::as_table_like) else {
        return Vec::new();
    };
    profiles
        .iter()
        .map(|(name, item)| {
            let upstreams = if let Some(ids) = item.get("use_upstreams").and_then(Item::as_array) {
                ids.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            } else {
                array_items(item.get("upstreams").or_else(|| doc.get("upstreams")))
                    .filter_map(|entry| string_field(entry, "id"))
                    .map(str::to_owned)
                    .collect()
            };
            Profile {
                name: name.into(),
                providers: upstreams,
                editable: profile_editable(item),
            }
        })
        .collect()
}

pub(super) fn profile_editable(item: &Item) -> bool {
    item.get("use_upstreams").is_some_and(Item::is_array) && item.get("upstreams").is_none()
}

pub(super) fn failure(message: String) -> Health {
    if let Some((upstream, variable)) = message
        .strip_prefix("upstream '")
        .and_then(|s| s.rsplit_once("': environment variable "))
        && let Some(variable) = variable.strip_suffix(" is not set")
    {
        return Health::MissingVariable {
            upstream: upstream.into(),
            variable: variable.into(),
        };
    }
    Health::InvalidConfig { message }
}
