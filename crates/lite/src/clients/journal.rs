use super::{
    Error, Record, files, invalid,
    settings::{self, Format},
};
use crate::edit::{self, ErrorCode};
use monoize_control::{ClientFile, ClientKind, ClientPreview, ClientStatus};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Journal {
    pub records: Records,
    pending: Option<Pending>,
}

// Keep newer clients opaque when the user runs an older Lite binary.
#[derive(Default, Serialize, Deserialize)]
#[serde(try_from = "HashMap<String,Value>")]
pub(super) struct Records {
    #[serde(flatten)]
    pub known: HashMap<ClientKind, Record>,
    #[serde(flatten)]
    unknown: HashMap<String, Value>,
}

impl TryFrom<HashMap<String, Value>> for Records {
    type Error = serde_json::Error;
    fn try_from(values: HashMap<String, Value>) -> Result<Self, Self::Error> {
        let mut records = Self::default();
        for (name, value) in values {
            if let Ok(kind) = name.parse() {
                records.known.insert(kind, serde_json::from_value(value)?);
            } else {
                records.unknown.insert(name, value);
            }
        }
        Ok(records)
    }
}

#[derive(Serialize, Deserialize)]
struct Pending {
    client: ClientKind,
    record: Record,
    writes: Vec<Write>,
}

#[derive(Serialize, Deserialize)]
struct Write {
    file: files::ClientFile,
    next: Option<String>,
    mode: Option<u32>,
}

impl Journal {
    pub fn is_empty(&self) -> bool {
        self.records.known.is_empty() && self.records.unknown.is_empty() && self.pending.is_none()
    }

    // The journal includes the previous connection until every rename succeeds.
    // If the process died, reconcile individual renames before the next operation.
    pub fn open() -> Result<Self, Error> {
        let mut journal = files::journal()?;
        if let Some(pending) = journal.pending.take() {
            let previous = journal
                .records
                .known
                .get(&pending.client)
                .and_then(|r| r.key.as_ref());
            if pending
                .record
                .key
                .as_ref()
                .is_some_and(|lease| lease.saved(previous))
                && (previous.is_none()
                    || pending
                        .writes
                        .iter()
                        .all(|w| files::contents(&w.file.path).is_ok_and(|s| s == w.next)))
            {
                journal.records.known.insert(pending.client, pending.record);
            } else {
                rollback(&pending.writes)?;
            }
            files::save(&journal)?;
        }
        Ok(journal)
    }

    pub fn apply(
        &mut self,
        client: ClientKind,
        plan: Changes,
        mut record: Record,
        save_key: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        record.files = plan.files;
        if plan.writes.is_empty() && self.records.known.get(&client) == Some(&record) {
            return save_key();
        }
        let pending = Pending {
            client,
            record,
            writes: plan.writes,
        };
        self.pending = Some(pending);
        files::save(self)?;
        let pending = self.pending.take().unwrap();
        let result = pending
            .writes
            .iter()
            .try_for_each(|w| w.file.replace(w.next.as_deref(), w.mode))
            .and_then(|()| save_key());
        if let Err(error) = result {
            rollback(&pending.writes)?;
            files::save(self)?;
            return Err(error);
        }
        self.records.known.insert(client, pending.record);
        files::save(self)
    }
}

fn rollback(writes: &[Write]) -> Result<(), Error> {
    let mut errors = Vec::new();
    for write in writes.iter().rev() {
        let result = files::owned(&write.file.path).and_then(|now| {
            if now.source == write.next {
                now.replace(write.file.source.as_deref(), write.file.mode)?;
            }
            Ok(())
        });
        if let Err(e) = result {
            errors.push(e.message);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(edit::error(ErrorCode::File, errors.join("\n")))
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    edit: Option<UserEdit>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct UserEdit {
    link: Option<PathBuf>,
    format: Format,
    mode: Option<u32>,
    original: Option<String>,
    written: String,
    change: String,
}

impl Entry {
    pub fn state(&self) -> ClientFile {
        let mut result = self.preview();
        let state = if let Some(edit) = &self.edit {
            files::contents(&self.path).and_then(|text| {
                if text.as_ref() == Some(&edit.written) {
                    return Ok(ClientStatus::Current);
                }
                if let Some(text) = text {
                    edit.format.parse(&text)?;
                }
                Ok(ClientStatus::Changed)
            })
        } else {
            self.private_state()
        };
        match state {
            Ok(status) => result.status = status,
            Err(error) => {
                result.status = ClientStatus::Unreadable;
                result.message = Some(error.message);
            }
        }
        result
    }

    fn private_state(&self) -> Result<ClientStatus, Error> {
        files::no_link(&self.path)?;
        if self.path.is_dir() {
            return Err(invalid(format!(
                "Move this folder aside to make room for the file: {}",
                self.path.display()
            )));
        }
        if !self.path.try_exists().map_err(|e| invalid(e.to_string()))? {
            return Ok(ClientStatus::Changed);
        }
        if self
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.ends_with(".config.toml"))
            && let Some(text) = files::contents(&self.path)?
        {
            Format::Toml
                .parse(&text)
                .map_err(|e| settings::explain(&self.path, e))?;
        }
        Ok(ClientStatus::Current)
    }

    fn preview(&self) -> ClientFile {
        let change = match &self.edit {
            Some(edit) => edit.change.clone(),
            None => match self
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
            {
                "codex-models.json" => "Private model catalog for Codex",
                "Claude Desktop - Monoize.json" => {
                    "Import configuration with the gateway address, Claude models and a private key"
                }
                name if name.ends_with(".key") => "Private API key",
                name if name.ends_with(".ts") => "Provider extension for Monoize",
                _ => "Private settings for Monoize",
            }
            .into(),
        };
        ClientFile {
            path: self.path.display().to_string(),
            change,
            status: ClientStatus::Current,
            message: None,
        }
    }

    pub fn undo(&self) -> Result<(), Error> {
        let Some(edit) = &self.edit else {
            return files::remove_owned(&self.path);
        };
        if let Some(path) = &edit.link
            && !path.is_symlink()
        {
            let file = files::read(path)?;
            if edit.copied(&file) {
                let (text, mode) = edit.original(&file)?;
                file.replace(text.as_deref(), mode)?;
            }
        }
        let file = files::read(&self.path)?;
        let (text, mode) = edit.original(&file)?;
        file.replace(text.as_deref(), mode)
    }
}

impl UserEdit {
    fn original(&self, file: &files::ClientFile) -> Result<(Option<String>, Option<u32>), Error> {
        let Some(source) = &file.source else {
            return Ok((None, None));
        };
        let text = if *source == self.written {
            self.original.clone()
        } else {
            settings::restore(self.format, self.original.as_deref(), &self.written, source)
                .map_err(|e| settings::explain(&file.path, e))?
        };
        Ok((text, self.mode))
    }

    // ZCode sometimes replaces a symlink when normalizing its provider file.
    fn copied(&self, file: &files::ClientFile) -> bool {
        self.link.as_ref() == Some(&file.path)
            && self.format == Format::Json
            && file
                .source
                .as_deref()
                .is_some_and(|s| super::zcode::has_copy(self.original.as_deref(), &self.written, s))
    }
}

pub(super) struct Target {
    pub file: files::ClientFile,
    pub changed: bool,
    link: Option<PathBuf>,
    format: Format,
    original: Option<String>,
    mode: Option<u32>,
    pub data: Value,
}

impl Target {
    pub fn open(path: &Path, format: Format, previous: &[Entry]) -> Result<Self, Error> {
        let file = files::read(path)?;
        let prior = previous.iter().find_map(|e| {
            e.edit
                .as_ref()
                .filter(|edit| e.path == file.path || edit.copied(&file))
        });
        let changed = prior.is_some_and(|edit| file.source.as_ref() != Some(&edit.written));
        let (original, mode) = match prior {
            Some(edit) => edit.original(&file)?,
            None => (file.source.clone(), file.mode),
        };
        let data = format
            .parse(original.as_deref().unwrap_or_default())
            .map_err(|e| settings::explain(path, e))?;
        Ok(Self {
            file,
            changed,
            link: path.is_symlink().then(|| files::leaf(path)).transpose()?,
            format,
            original,
            mode,
            data,
        })
    }
}

#[derive(Default)]
pub(super) struct Changes {
    files: Vec<Entry>,
    writes: Vec<Write>,
    removed: Vec<ClientFile>,
    sources: Sha256,
}

impl Changes {
    pub fn keep(&mut self, entry: Entry) {
        self.files.push(entry);
    }

    pub fn add(&mut self, target: Target, patch: Value, token: &str) -> Result<(), Error> {
        let Target {
            file,
            link,
            format,
            mode,
            original,
            ..
        } = target;
        let written = format
            .apply(original.as_deref().unwrap_or_default(), &patch)
            .map_err(|e| settings::explain(&file.path, e))?;
        let mut change = String::new();
        describe(&mut change, "", &patch, token);
        let private = written.contains(token.rsplit(':').next().unwrap());
        let next_mode = if private { Some(0o600) } else { mode };
        let edit = UserEdit {
            link,
            format,
            mode,
            original,
            written,
            change,
        };
        self.schedule(file, None, Some(edit), next_mode)
    }

    pub fn owned(&mut self, path: &Path, content: String, previous: &[Entry]) -> Result<(), Error> {
        let file = files::owned(path)?;
        if file.source.is_some()
            && !previous
                .iter()
                .any(|e| e.path == file.path && e.edit.is_none())
        {
            return Err(edit::error(
                ErrorCode::AlreadyExists,
                format!(
                    "{} already exists. Move it aside and try again.",
                    path.display()
                ),
            ));
        }
        self.schedule(file, Some(content), None, Some(0o600))
    }

    fn schedule(
        &mut self,
        file: files::ClientFile,
        owned: Option<String>,
        edit: Option<UserEdit>,
        mode: Option<u32>,
    ) -> Result<(), Error> {
        file.check_writable()?;
        self.sources.update(serde_json::to_vec(&file).unwrap());
        let path = file.path.clone();
        if self.files.iter().any(|e| e.path == path) {
            return Err(invalid("Two settings files point to the same file."));
        }
        let next = owned
            .as_ref()
            .or_else(|| edit.as_ref().map(|e| &e.written))
            .unwrap();
        if file.source.as_ref() != Some(next) || file.mode.zip(mode).is_some_and(|(a, b)| a != b) {
            let next = owned.unwrap_or_else(|| edit.as_ref().unwrap().written.clone());
            self.writes.push(Write {
                file,
                next: Some(next),
                mode,
            });
        }
        self.files.push(Entry { path, edit });
        Ok(())
    }

    pub fn remove_obsolete(&mut self, previous: &[Entry]) -> Result<(), Error> {
        for entry in previous {
            if self.files.iter().any(|e| e.path == entry.path) {
                continue;
            }
            let file = files::owned(&entry.path)?;
            self.sources.update(serde_json::to_vec(&file).unwrap());
            let (next, mode) = match &entry.edit {
                Some(edit) => edit.original(&file)?,
                None => (None, None),
            };
            let mut undo = entry.preview();
            undo.change = if entry.edit.is_none() {
                "Remove private file"
            } else {
                "Restore previous settings"
            }
            .into();
            self.removed.push(undo);
            self.writes.push(Write { file, next, mode });
        }
        Ok(())
    }

    pub fn preview(&self, revision: &str, prior: Option<&Record>) -> ClientPreview {
        let files: Vec<_> = self
            .files
            .iter()
            .map(Entry::preview)
            .chain(self.removed.iter().cloned())
            .collect();
        let mut hash = Sha256::new();
        hash.update(revision);
        hash.update(serde_json::to_vec(&(prior, &files)).unwrap());
        hash.update(self.sources.clone().finalize());
        ClientPreview {
            files,
            revision: hex::encode(hash.finalize()),
        }
    }
}

fn describe(out: &mut String, prefix: &str, value: &Value, token: &str) {
    if let Some(object) = value.as_object() {
        for (key, value) in object {
            let name = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            describe(out, &name, value, token);
        }
    } else {
        let text = if prefix == "openai_base_url"
            && let Some((base, _)) = value.as_str().and_then(|url| url.rsplit_once("/c/"))
        {
            format!("\"{base}/c/***/v1\"")
        } else if matches!(
            prefix.rsplit('.').next(),
            Some(
                "ANTHROPIC_AUTH_TOKEN"
                    | "experimental_bearer_token"
                    | "apiKey"
                    | "api_key"
                    | "inferenceGatewayApiKey"
            )
        ) {
            "\"***\"".into()
        } else {
            value.to_string().replace(
                serde_json::to_string(token).unwrap().trim_matches('"'),
                "***",
            )
        };
        out.push_str(&format!("+ {prefix} = {text}\n"));
    }
}
