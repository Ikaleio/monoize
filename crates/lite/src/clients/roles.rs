//! A client's native choices and the ordinary key rules needed for fixed wire IDs.

use super::{ClientKind, ClientSettings, Error, Record, edit, invalid};
use crate::auth::keys::{Key, KeyConfig};
use crate::edit::{ErrorCode, Prepared, View};
use monoize_core::api_keys::UpdateApiKeyRequest;
use monoize_core::monoize_routing::redirects::{
    CompiledModelRedirectRule, ModelRedirectRule, RequestKind, compile_model_redirects,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub(super) struct Role {
    pub id: &'static str,
    name: &'static str,
    route: Route,
}

enum Route {
    Setting,
    Family(&'static str),
    Work(RequestKind),
}

const fn setting(id: &'static str, name: &'static str) -> Role {
    Role {
        id,
        name,
        route: Route::Setting,
    }
}

const fn family(id: &'static str, name: &'static str, pattern: &'static str) -> Role {
    Role {
        id,
        name,
        route: Route::Family(pattern),
    }
}

const fn work(id: &'static str, name: &'static str, kind: RequestKind) -> Role {
    Role {
        id,
        name,
        route: Route::Work(kind),
    }
}

// Match both claude-3-5-haiku and claude-haiku-5-5. Do not consume arbitrary
// suffixes: flash-image and mini-tts are not small conversation models.
macro_rules! claude {
    ($tier:literal) => {
        concat!(
            r"(?i)(?:anthropic/)?claude-(?:\d+(?:[.-]\d+)*-)?",
            $tier,
            r"(?:[.-]\d+)*(?:-latest)?"
        )
    };
}
macro_rules! gpt {
    ($tier:literal) => {
        concat!(
            r"(?i)(?:openai/)?gpt-\d+(?:\.\d+)*o?-(?:codex-)?",
            $tier,
            r"(?:-\d+|-(?:latest|preview))*"
        )
    };
}
macro_rules! gemini {
    ($tier:literal) => {
        concat!(
            r"(?i)(?:google/|models/)?gemini-(?:\d+(?:\.\d+)*-)?",
            $tier,
            r"(?:-\d+|-(?:latest|preview|exp|low|medium|high|xhigh))*"
        )
    };
}

const CLAUDE: &[Role] = &[
    family("role_haiku", "Haiku", claude!("haiku")),
    family("role_sonnet", "Sonnet", claude!("sonnet")),
    family("role_opus", "Opus", claude!("opus")),
    family("role_fable", "Fable", claude!("fable")),
    setting("role_subagent", "Subagents"),
    work("role_auxiliary", "Background work", RequestKind::Auxiliary),
    setting("role_web", "Web search"),
    work("role_compaction", "Compaction", RequestKind::Compaction),
];
const CODEX: &[Role] = &[
    family(
        "role_luna",
        "Luna, Mini and Nano",
        gpt!("(?:luna|mini|nano)"),
    ),
    family("role_terra", "Terra", gpt!("terra")),
    family("role_sol", "Sol", gpt!("sol")),
    family("role_astra", "Astra", gpt!("astra")),
    setting("role_subagent", "Subagents"),
    setting("role_review", "Code review"),
    work("role_title", "Conversation titles", RequestKind::Title),
    family(
        "role_image",
        "Image generation",
        r"(?i)(?:openai/)?gpt-image-\d+(?:\.\d+)*(?:-[a-z0-9]+)*",
    ),
];
const AGY: &[Role] = &[
    family("role_flash_lite", "Flash Lite", gemini!("flash-lite")),
    family("role_flash", "Flash", gemini!("flash")),
    family("role_pro", "Pro", gemini!("pro")),
    family("role_neon", "Neon", gemini!("neon")),
    work("role_subagent", "Subagents", RequestKind::Subagent),
    family(
        "role_image",
        "Image generation",
        gemini!("(?:(?:flash(?:-lite)?|pro|neon)-)?image"),
    ),
];

pub(super) fn table(kind: ClientKind) -> &'static [Role] {
    match kind {
        ClientKind::ClaudeCode => CLAUDE,
        ClientKind::Codex => CODEX,
        ClientKind::Agy => AGY,
        _ => &[],
    }
}

impl Role {
    fn rule(&self, settings: &ClientSettings) -> Option<ModelRedirectRule> {
        let (pattern, request_kind) = match self.route {
            Route::Setting => return None,
            Route::Family(pattern) => (pattern, None),
            Route::Work(kind) => (".*", Some(kind)),
        };
        Some(ModelRedirectRule {
            replace: settings.options.get(self.id)?.clone(),
            pattern: pattern.into(),
            request_kind,
        })
    }
}

/// Only exact, unambiguous matches still belong to the connection. A missing rule
/// must stay missing on later launches, even after the option has been cleared.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Ownership {
    owned: Vec<(String, ModelRedirectRule)>,
    detached: BTreeSet<String>,
}

impl Ownership {
    pub fn expected(&self) -> impl Iterator<Item = &ModelRedirectRule> {
        self.owned.iter().map(|(_, rule)| rule)
    }

    pub fn edited(&self) -> bool {
        !self.detached.is_empty()
    }

    pub fn changes(prior: Option<&Record>, key: Option<&Key>) -> BTreeSet<String> {
        let Some((lease, key)) = prior.and_then(|p| p.key.as_ref()).zip(key) else {
            return BTreeSet::new();
        };
        let mut changed = lease.roles.detached.clone();
        let mut previous = None;
        for (id, rule) in &lease.roles.owned {
            let mut positions = key
                .config
                .redirects
                .iter()
                .enumerate()
                .filter(|(_, r)| *r == rule);
            let Some((position, _)) = positions.next() else {
                changed.insert(id.clone());
                continue;
            };
            if positions.next().is_some() {
                changed.insert(id.clone());
            }
            // Priority is part of an ordered rule. Do not undo a hand reorder.
            if previous.is_some_and(|last| position < last) {
                changed.extend(lease.roles.owned.iter().map(|(id, _)| id.clone()));
                break;
            }
            previous = Some(position);
        }
        changed
    }
}

pub(super) struct Rules {
    pub ownership: Ownership,
    redirects: Vec<ModelRedirectRule>,
    pub compiled: Vec<CompiledModelRedirectRule>,
}

impl Rules {
    pub fn plan(
        kind: ClientKind,
        prior: Option<&Record>,
        key: Option<&Key>,
        settings: &mut ClientSettings,
        explicit: bool,
    ) -> Result<Self, Error> {
        let mut detached = Ownership::changes(prior, key);
        if !explicit {
            for id in &detached {
                settings.options.remove(id);
            }
        }
        let roles = table(kind);
        let selected: Vec<_> = roles
            .iter()
            .filter_map(|role| Some((role, role.rule(settings)?)))
            .collect();
        let previous = prior.and_then(|r| r.key.as_ref()).map(|lease| &lease.roles);
        let redirects = merge(key, previous, &detached, &selected, explicit)?;
        let compiled = compile_model_redirects(&redirects).map_err(invalid)?;
        let mut owned = Vec::with_capacity(selected.len());
        for (rule, pattern) in redirects.iter().zip(&compiled) {
            let Some((role, _)) = selected.iter().find(|(_, chosen)| chosen == rule) else {
                continue;
            };
            if key.is_some_and(|k| !k.auth.allows_model(&rule.replace)) {
                return Err(invalid(format!(
                    "This client's API key does not allow {} for {}.",
                    rule.replace, role.name
                )));
            }
            if rule.request_kind.is_none() {
                check_conflict(roles, settings, pattern, role, &rule.replace)?;
            }
            detached.remove(role.id);
            owned.push((role.id.to_owned(), rule.clone()));
        }
        Ok(Self {
            ownership: Ownership { owned, detached },
            redirects,
            compiled,
        })
    }

    pub fn save(
        self,
        view: &View,
        key: Option<&Key>,
        new_key: Option<KeyConfig>,
    ) -> Result<Option<Prepared>, Error> {
        let path = &view.service.config_path;
        if let Some(mut new) = new_key {
            new.redirects = self.redirects;
            return edit::save(path, view, |doc, v| edit::keys::create(doc, v, new)).map(Some);
        }
        let key = key.ok_or_else(edit::keys::missing_key)?;
        if self.redirects == key.config.redirects {
            return Ok(None);
        }
        let patch = UpdateApiKeyRequest {
            model_redirects: Some(self.redirects),
            ..Default::default()
        };
        edit::save(path, view, |doc, v| {
            edit::keys::update(doc, v, key.id(), patch)
        })
        .map(Some)
    }
}

fn merge(
    key: Option<&Key>,
    previous: Option<&Ownership>,
    detached: &BTreeSet<String>,
    selected: &[(&Role, ModelRedirectRule)],
    explicit: bool,
) -> Result<Vec<ModelRedirectRule>, Error> {
    let previous = previous.map_or(&[][..], |p| p.owned.as_slice());
    let current = key.map_or(&[][..], |k| k.config.redirects.as_slice());
    let mut result = Vec::with_capacity(current.len().max(selected.len()));
    let mut end = None;
    let mut first_family = None;
    // Keep the user's rules on the same side of every existing role, including
    // fallbacks after our last rule. A replacement reuses its own slot.
    for (index, rule) in current.iter().enumerate() {
        if let Some((id, _)) = previous
            .iter()
            .find(|(id, old)| !detached.contains(id) && old == rule)
        {
            if let Some((_, new)) = selected.iter().find(|(role, _)| role.id == id) {
                if new.request_kind.is_none() {
                    first_family.get_or_insert(result.len());
                }
                result.push(new.clone());
            }
            end = Some(result.len());
        } else if explicit
            && let Some((role, _)) = selected.iter().find(|(_, new)| {
                new.pattern == rule.pattern && new.request_kind == rule.request_kind
            })
        {
            let number = index + 1;
            return Err(edit::error(
                ErrorCode::RoleRuleConflict(role.id, number),
                format!(
                    "{} is already set by rule {number} on the API Keys page. Edit or remove it there first.",
                    role.name
                ),
            ));
        } else {
            result.push(rule.clone());
        }
    }
    let mut end = end.unwrap_or(result.len());
    let mut work = first_family.unwrap_or(end);
    for (_, rule) in selected {
        if result.contains(rule) {
            continue;
        }
        if rule.request_kind.is_some() {
            result.insert(work, rule.clone());
            work += 1;
        } else {
            result.insert(end, rule.clone());
        }
        end += 1;
    }
    Ok(result)
}

fn check_conflict(
    roles: &[Role],
    settings: &ClientSettings,
    pattern: &CompiledModelRedirectRule,
    blocker: &Role,
    target: &str,
) -> Result<(), Error> {
    let main = setting("model", "Starting model");
    for option in std::iter::once(&main).chain(roles) {
        let Some(value) = settings.options.get(option.id) else {
            continue;
        };
        if value != target && pattern.matches(value, None) {
            return Err(edit::error(
                ErrorCode::RoleConflict(blocker.id, option.id),
                format!(
                    "{} is set to {target}, so {} cannot use {value}.",
                    blocker.name, option.name
                ),
            ));
        }
    }
    Ok(())
}
