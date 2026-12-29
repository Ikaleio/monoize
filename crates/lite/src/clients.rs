mod agent;
mod agy;
mod catalog;
mod claude;
mod claude_desktop;
mod codex;
mod detect;
mod dsh;
mod files;
mod fx;
mod journal;
mod keys;
mod kimi;
mod omp;
mod opencode;
mod pi;
mod roles;
mod settings;
mod zcode;

use crate::edit::{self, Error, View, invalid};
use catalog::Catalog;
use journal::{Changes, Entry, Journal, Target};
use keys::Lease;
use monoize_control::{
    ClientKind, ClientLaunch, ClientMode, ClientSettings, ClientState, ClientStatus, ClientUndo,
    Health,
};
use monoize_core::handlers::ModelProfile;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use settings::Format;
use std::path::{Path, PathBuf};

struct Client {
    kind: ClientKind,
    name: &'static str,
    bin: &'static str,
    desktop: Option<&'static str>,
    ide: Option<&'static str>,
    modes: &'static [ClientMode],
    options: &'static [&'static str],
    configure: fn(&mut Plan<'_>) -> Result<(), Error>,
}

fn clients() -> impl Iterator<Item = &'static Client> {
    ClientKind::ALL.iter().copied().map(registered)
}

#[derive(Serialize, Deserialize)]
struct Record {
    settings: ClientSettings,
    key: Option<Lease>,
    signed_in: bool,
    files: Vec<Entry>,
}

fn defaults() -> ClientSettings {
    ClientSettings {
        mode: ClientMode::Launch,
        options: Default::default(),
    }
}

struct Plan<'a> {
    base: &'a str,
    token: String,
    catalog: &'a Catalog,
    model: &'a str,
    profile: &'a ModelProfile,
    prior: Option<&'a Record>,
    settings: &'a ClientSettings,
    action: &'a Action,
    signed_in: bool,
    launch: ClientLaunch,
    changes: Changes,
}

impl Plan<'_> {
    fn option(&self, id: &str) -> Option<&str> {
        self.settings.options.get(id).map(String::as_str)
    }

    fn previous(&self) -> &[Entry] {
        self.prior.map_or(&[], |r| r.files.as_slice())
    }

    fn target(&self, path: &Path, format: Format) -> Result<Target, Error> {
        Target::open(path, format, self.previous())
    }

    fn add(&mut self, target: Target, patch: Value) -> Result<(), Error> {
        if matches!(
            self.action,
            Action::Refresh | Action::Launch | Action::App(_)
        ) && let Some(old) = self.previous().iter().find(|e| e.path == target.file.path)
            && old.changed(&target.file)
        {
            self.changes.keep(old.clone());
            return Ok(());
        }
        self.changes.add(target, patch, &self.token)
    }

    fn owned(&mut self, path: &Path, content: String) -> Result<(), Error> {
        self.changes.owned(
            path,
            content,
            self.prior.map_or(&[], |r| r.files.as_slice()),
        )
    }

    fn json(&mut self, path: &Path, value: &Value) -> Result<(), Error> {
        self.owned(path, serde_json::to_string_pretty(value).unwrap() + "\n")
    }

    fn sign_in(&mut self, args: &[&str]) -> Result<bool, Error> {
        if !matches!(self.action, Action::Refresh)
            && !(matches!(self.action, Action::Launch) && self.default_mode())
        {
            self.signed_in = detect::signed_in(Path::new(&self.launch.program), args)?;
        }
        Ok(self.signed_in)
    }

    fn default_mode(&self) -> bool {
        self.settings.mode == ClientMode::Default
    }

    fn free(&self, used: impl Fn(&str) -> bool) -> String {
        let mut id = String::from("monoize");
        for n in 2.. {
            if !used(&id) {
                break;
            }
            id = format!("monoize-{n}");
        }
        id
    }

    fn occupied(&self, path: &Path) -> bool {
        path.is_symlink()
            || path.exists()
                && !crate::files::resolve(path)
                    .is_ok_and(|p| self.previous().iter().any(|e| e.path == p))
    }
}

impl Client {
    fn start<'a>(
        &self,
        catalog: &'a Catalog,
        settings: &ClientSettings,
        action: &Action,
    ) -> Result<&'a (String, ModelProfile), Error> {
        if settings.mode == ClientMode::Export {
            return catalog
                .models
                .iter()
                .find(|(id, profile)| claude_desktop::supported(id, profile))
                .ok_or_else(claude_desktop::no_models);
        }
        if matches!(action, Action::App(_)) && self.kind == ClientKind::Agy {
            return catalog
                .models
                .first()
                .ok_or_else(|| invalid("Add a conversation model before launching an app."));
        }
        catalog
            .select(settings)
            .ok_or_else(|| invalid("Choose a starting model in Clients before launching."))
    }

    fn choices(&self, action: &Action, prior: Option<&Record>) -> Result<ClientSettings, Error> {
        let settings = match action {
            Action::Set(s, _) | Action::Preview(s) => s.clone(),
            _ => prior.map(|r| r.settings.clone()).unwrap_or_else(defaults),
        };
        if matches!(action, Action::Launch) && settings.mode == ClientMode::Export {
            return Err(invalid(
                "Import the prepared file in Claude Desktop instead of launching the CLI.",
            ));
        }
        if !self.modes.contains(&settings.mode) {
            return Err(invalid(
                if self.kind == ClientKind::Fx && settings.mode == ClientMode::Launch {
                    "Add fx to the model list before launching it."
                } else {
                    "This client does not support that connection mode."
                },
            ));
        }
        Ok(settings)
    }

    fn state(&self, view: &View, record: Option<&Record>, catalog: &Catalog) -> ClientState {
        let files: Vec<_> = record
            .into_iter()
            .flat_map(|r| &r.files)
            .map(Entry::state)
            .collect();
        let key = record
            .and_then(|r| r.key.as_ref())
            .and_then(|k| k.find(view));
        let active = record.filter(|r| r.key.is_some()).map(|r| r.settings.mode);
        let status = files
            .iter()
            .map(|f| f.status)
            .max()
            .unwrap_or(ClientStatus::Current);
        let status = if active.is_some() && !key.is_some_and(|k| k.active()) {
            status.max(ClientStatus::Changed)
        } else {
            status
        };
        ClientState {
            client: self.kind,
            name: self.name.into(),
            apps: detect::apps(self),
            modes: self.modes.to_vec(),
            active,
            export_path: files
                .first()
                .filter(|_| active == Some(ClientMode::Export))
                .map(|f| f.path.clone()),
            status,
            key_id: key.map(|k| k.id().into()),
            last_used_at: key.and_then(|k| k.response().last_used_at),
            options: catalog.options(self, record, key),
            files,
        }
    }

    fn program(&self, action: &Action, mode: ClientMode) -> Result<PathBuf, Error> {
        if let Action::App(kind) = action {
            return detect::application(self.kind, *kind);
        }
        if matches!(action, Action::Refresh) || mode == ClientMode::Export {
            return Ok(PathBuf::new());
        }
        if (mode != ClientMode::Launch || matches!(self.kind, ClientKind::Agy | ClientKind::Kimi))
            && !matches!(action, Action::Launch)
            && detect::apps(self).iter().any(|app| app.installed)
            && detect::program(self.bin).is_none()
        {
            if matches!(self.kind, ClientKind::Codex | ClientKind::ClaudeCode) {
                return detect::companion(self).ok_or_else(|| {
                    invalid(format!(
                        "Cannot check the {} sign-in. Install its CLI or local extension first.",
                        self.name
                    ))
                });
            }
            return Ok(PathBuf::new());
        }
        detect::require(self.bin)
    }
}

pub(super) fn discover_versions() {
    for client in clients().filter(|c| !c.modes.contains(&ClientMode::Export)) {
        if let Some(path) = detect::program(client.bin) {
            detect::version(&path, true);
        }
    }
}

pub(super) fn states(view: &View) -> Result<Vec<ClientState>, Error> {
    let journal = files::journal()?;
    let common = Catalog::load(view, None, None, None)?;
    clients()
        .map(|client| {
            let record = journal.records.get(&client.kind);
            let key = record
                .and_then(|r| r.key.as_ref())
                .and_then(|key| key.find(view));
            let manual = record.map(|r| &r.settings).filter(|s| {
                s.options
                    .get("model")
                    .is_some_and(|name| !common.models.iter().any(|(id, _)| id == name))
            });
            let restricted = key.is_some_and(|k| {
                !k.config.allowed_models.is_empty() || !k.config.redirects.is_empty()
            });
            let custom = if manual.is_some() || restricted {
                Some(Catalog::load(view, key, manual, None).or_else(|e| {
                    if manual.is_some() {
                        Catalog::load(view, key, None, None)
                    } else {
                        Err(e)
                    }
                })?)
            } else {
                None
            };
            Ok(client.state(view, record, custom.as_ref().unwrap_or(&common)))
        })
        .collect()
}

pub(super) enum Action {
    Preview(ClientSettings),
    Set(ClientSettings, Option<String>),
    Launch,
    App(monoize_control::ClientAppKind),
    Refresh,
}

pub(super) fn change(view: &View, kind: ClientKind, action: Action) -> Result<Value, Error> {
    let client = registered(kind);
    let _lock = (!matches!(action, Action::Preview(_)))
        .then(files::lock)
        .transpose()?;
    let mut journal = if _lock.is_some() {
        Journal::open()?
    } else {
        files::journal()?
    };
    let prior = journal.records.get(&kind);
    let mut settings = client.choices(&action, prior)?;
    let access = view
        .access
        .as_ref()
        .filter(|_| matches!(view.service.health, Health::Running))
        .ok_or_else(|| invalid("Start a working Lite gateway before connecting a client."))?;
    let prefix = access.prefix.as_ref().map_err(invalid)?;
    let prior_lease = prior.and_then(|r| r.key.as_ref());
    if let Some(lease) = prior_lease {
        lease.check(view)?;
    }
    let key = prior_lease.and_then(|k| k.find(view));
    if key.is_some_and(|k| !k.active()) {
        return Err(invalid(
            "Enable or renew this client's API key before connecting.",
        ));
    }
    if matches!(action, Action::Refresh) && key.is_none() {
        return Ok(Value::Null);
    }
    let explicit = matches!(action, Action::Set(..) | Action::Preview(..));
    let roles = roles::Rules::plan(kind, prior, key, &mut settings, explicit)?;
    let catalog = Catalog::load(view, key, Some(&settings), Some(&roles))?;
    catalog.validate(client, &settings)?;
    let (model, profile) = client.start(&catalog, &settings, &action)?;
    let (mut lease, new_key) = if let Some(lease) = prior_lease.filter(|_| key.is_some()) {
        (lease.clone(), None)
    } else {
        let (lease, key) = Lease::new(view, client);
        (lease, Some(key))
    };
    lease.remember(&roles);
    let secret = key
        .and_then(|k| k.config.key.as_deref())
        .or_else(|| new_key.as_ref()?.key.as_deref())
        .filter(|key| !key.contains("${"))
        .ok_or_else(|| invalid("This client needs a literal API key."))?;
    let program = client.program(&action, settings.mode)?;
    let mut plan = Plan {
        base: &access.base_url,
        token: format!("{prefix}{secret}"),
        catalog: &catalog,
        model,
        profile,
        prior,
        settings: &settings,
        action: &action,
        signed_in: prior.is_some_and(|r| r.signed_in),
        launch: ClientLaunch {
            program: program.display().to_string(),
            ..Default::default()
        },
        changes: Default::default(),
    };
    (client.configure)(&mut plan)?;
    plan.changes
        .remove_obsolete(prior.map_or(&[], |r| r.files.as_slice()))?;
    match &action {
        Action::Preview(_) => {
            return Ok(json!(plan.changes.preview(&view.service.revision, prior)));
        }
        Action::Set(_, Some(revision))
            if plan.changes.preview(&view.service.revision, prior).revision != *revision =>
        {
            return Err(edit::stale());
        }
        _ => {}
    }
    let preferences = matches!(action, Action::Set(..))
        && settings.mode == ClientMode::Launch
        && prior_lease.is_none();
    let Plan {
        changes,
        launch,
        signed_in,
        ..
    } = plan;
    let record = Record {
        settings,
        key: (!preferences).then_some(lease),
        signed_in,
        files: vec![],
    };
    let mut next = None;
    if preferences {
        journal.records.insert(kind, record);
        files::save(&journal)?;
    } else {
        journal.apply(kind, changes, record, || {
            next = roles.save(view, key, new_key)?;
            Ok(())
        })?;
    }
    if matches!(action, Action::Launch | Action::App(_)) {
        return Ok(json!(launch));
    }
    if matches!(action, Action::Refresh) {
        return Ok(Value::Null);
    }
    let view = next.as_ref().map_or(view, |p| &p.view);
    Ok(json!(client.state(
        view,
        journal.records.get(&kind),
        &catalog
    )))
}

fn registered(kind: ClientKind) -> &'static Client {
    match kind {
        ClientKind::ClaudeCode => &claude::CLIENT,
        ClientKind::ClaudeDesktop => &claude_desktop::CLIENT,
        ClientKind::Codex => &codex::CLIENT,
        ClientKind::Pi => &pi::CLIENT,
        ClientKind::Omp => &omp::CLIENT,
        ClientKind::Opencode => &opencode::CLIENT,
        ClientKind::Fx => &fx::CLIENT,
        ClientKind::Agy => &agy::CLIENT,
        ClientKind::Kimi => &kimi::CLIENT,
        ClientKind::Zcode => &zcode::CLIENT,
        ClientKind::Dsh => &dsh::CLIENT,
    }
}

pub(super) fn follow_gateway(view: &View, previous: &View) -> Result<(), Error> {
    let journal = files::journal()?;
    for (kind, record) in journal.records {
        let Some(lease) = &record.key else {
            continue;
        };
        let catalog = kind == ClientKind::Codex && record.settings.mode == ClientMode::Default;
        if !catalog && previous.access.is_none() {
            continue;
        }
        if !catalog
            && previous.access == view.access
            && lease.find(previous).map(|k| k.id()) == lease.find(view).map(|k| k.id())
        {
            continue;
        }
        if let Err(error) = change(view, kind, Action::Refresh) {
            tracing::warn!(client=?kind, %error.message, "Could not update client settings");
        }
    }
    Ok(())
}

pub(super) fn undo(kind: Option<ClientKind>) -> Result<ClientUndo, Error> {
    let _lock = files::lock()?;
    let mut journal = Journal::open()?;
    let mut result = ClientUndo::default();
    journal.records.retain(|client, record| {
        if kind.is_some_and(|k| k != *client) {
            return true;
        }
        record.files.retain(|entry| match entry.undo() {
            Ok(()) => false,
            Err(error) => {
                result.errors.push(error.message);
                true
            }
        });
        if !record.files.is_empty() {
            return true;
        }
        if *client == ClientKind::Codex
            && let Err(error) = codex::clear_cache()
        {
            result.errors.push(error.message);
            return true;
        }
        if let Some(key) = &record.key
            && let Err(error) = key.remove(&mut result)
        {
            result.errors.push(error.message);
            return true;
        }
        false
    });
    files::save(&journal)?;
    Ok(result)
}
