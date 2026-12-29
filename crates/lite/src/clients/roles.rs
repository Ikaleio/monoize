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
const OMP: &[Role] = &[
    setting("role_smol", "Fast tasks"),
    setting("role_slow", "Complex tasks"),
    setting("role_tiny", "Titles and step summaries"),
    setting("role_vision", "Image input"),
    setting("role_plan", "Planning"),
    setting("role_commit", "Commit messages"),
    setting("role_memory", "Memory"),
    setting("role_task", "Delegated tasks"),
    setting("role_advisor", "Second opinion"),
    setting("role_widget", "Widgets"),
    setting("role_web", "Web search"),
    setting("role_judge", "Judging"),
];

pub(super) fn table(kind: ClientKind) -> &'static [Role] {
    match kind {
        ClientKind::ClaudeCode => CLAUDE,
        ClientKind::Codex => CODEX,
        ClientKind::Agy => AGY,
        ClientKind::Omp => OMP,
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
#[derive(Clone, Default, Serialize, Deserialize)]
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
    ) -> Result<Self, Error> {
        let detached = Ownership::changes(prior, key);
        for id in &detached {
            settings.options.remove(id);
        }
        let roles = table(kind);
        let mut selected = Vec::new();
        for conditional in [true, false] {
            for role in roles {
                if matches!(role.route, Route::Work(_)) != conditional {
                    continue;
                }
                if let Some(rule) = role.rule(settings) {
                    selected.push((role, rule));
                }
            }
        }
        let previous = prior.and_then(|r| r.key.as_ref()).map(|lease| &lease.roles);
        let redirects = merge(key, previous, &detached, &selected);
        let compiled = compile_model_redirects(&redirects).map_err(invalid)?;
        let mut owned = Vec::with_capacity(selected.len());
        for (role, rule) in selected {
            if key.is_some_and(|k| !k.auth.allows_model(&rule.replace)) {
                return Err(invalid(format!(
                    "This client's API key does not allow {} for {}.",
                    rule.replace, role.name
                )));
            }
            if rule.request_kind.is_none() {
                let i = redirects
                    .iter()
                    .position(|r| r == &rule)
                    .expect("merged rule");
                check_conflict(roles, settings, &compiled[i], role, &rule.replace)?;
            }
            owned.push((role.id.to_owned(), rule));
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
) -> Vec<ModelRedirectRule> {
    let previous = previous.map_or(&[][..], |p| p.owned.as_slice());
    // A launch or an unset must not change the priority of an edited rule. Only
    // a new choice needs the generated rules placed after the user's rules.
    let rebuild = key.is_none()
        || selected.iter().any(|(role, rule)| {
            !previous
                .iter()
                .any(|(id, old)| role.id == id && rule == old)
        });
    let mut result = key.map(|k| k.config.redirects.clone()).unwrap_or_default();
    result.retain(|rule| {
        let managed = previous
            .iter()
            .any(|(id, old)| !detached.contains(id) && old == rule);
        !managed || (!rebuild && selected.iter().any(|(_, keep)| rule == keep))
    });
    if rebuild {
        result.extend(selected.iter().map(|(_, rule)| rule.clone()));
    }
    result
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
