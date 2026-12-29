use super::{Client, ClientKind, Error, invalid, roles};
use crate::{
    auth::keys::{Key, KeyConfig},
    edit::{self, View},
};
use jiff::Timestamp;
use monoize_control::{ClientUndo, Health};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Lease {
    config: PathBuf,
    id: String,
    name: String,
    created: Timestamp,
    search_links: Option<bool>,
    pub roles: roles::Ownership,
}

impl Lease {
    pub fn new(view: &View, client: &Client) -> (Self, KeyConfig) {
        let created = Timestamp::now();
        let mut key = edit::keys::issue(client.name.into(), created);
        key.portable_reasoning = true;
        let search_links = (client.kind == ClientKind::Codex).then_some(true);
        key.downstream_wire.responses_search_links = search_links;
        let lease = Self {
            config: view.service.config_path.clone(),
            id: key.id(),
            name: client.name.into(),
            created,
            search_links,
            roles: roles::Ownership::default(),
        };
        (lease, key)
    }

    pub fn remember(&mut self, rules: &roles::Rules) {
        self.roles.clone_from(&rules.ownership);
    }

    pub fn find<'a>(&self, view: &'a View) -> Option<&'a Key> {
        if self.config != view.service.config_path {
            return None;
        }
        // Rotating a literal changes its digest. Match the original creation time
        // only if unambiguous; a matching display name alone never confers ownership.
        view.keys.find(&self.id).or_else(|| {
            let mut candidates = view
                .keys
                .rows
                .iter()
                .filter(|key| key.config.created_at == Some(self.created));
            let row = candidates.next()?;
            candidates.next().is_none().then_some(row)
        })
    }

    pub fn check(&self, view: &View) -> Result<(), Error> {
        if self.config != view.service.config_path {
            return Err(invalid(
                "Undo this client before using a different Lite configuration file.",
            ));
        }
        Ok(())
    }

    pub fn saved(&self, previous: Option<&Self>) -> bool {
        let view = edit::load(&self.config).view;
        let Some(key) = self.find(&view) else {
            return false;
        };
        let saved = &key.config.redirects;
        self.roles.expected().all(|rule| saved.contains(rule))
            && previous.is_none_or(|prior| {
                prior
                    .roles
                    .expected()
                    .all(|rule| !saved.contains(rule) || self.roles.expected().any(|r| r == rule))
            })
    }

    pub fn remove(&self, result: &mut ClientUndo) -> Result<(), Error> {
        if !self.config.try_exists().map_err(|e| {
            invalid(format!(
                "Cannot read {}: {e}. Check permissions and run undo again.",
                self.config.display()
            ))
        })? {
            return Ok(());
        }
        let view = edit::load(&self.config).view;
        if matches!(view.service.health, Health::InvalidConfig { .. }) {
            return Err(invalid(format!(
                "Fix {}, then run undo again to remove the API key.",
                self.config.display()
            )));
        }
        let Some(key) = self.find(&view) else {
            return Ok(());
        };
        let mut expected = KeyConfig {
            key: key.config.key.clone(),
            name: self.name.clone(),
            enabled: true,
            created_at: Some(self.created),
            portable_reasoning: true,
            redirects: self.roles.expected().cloned().collect(),
            ..Default::default()
        };
        expected.downstream_wire.responses_search_links = self.search_links;
        if self.roles.edited() || key.id() != self.id || *key.config != expected {
            result.kept_keys.push(key.id().into());
            return Ok(());
        }
        edit::save(&self.config, &view, |doc, v| {
            edit::keys::remove(doc, v, std::slice::from_ref(&self.id))
        })?;
        Ok(())
    }
}
