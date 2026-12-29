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
    pub records: HashMap<ClientKind, Record>,
    pending: Option<Pending>,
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
        self.records.is_empty() && self.pending.is_none()
    }

    // The journal includes the previous connection until every rename succeeds.
    // If the process died, reconcile individual renames before the next operation.
    pub fn open() -> Result<Self, Error> {
        let mut journal = files::journal()?;
        if let Some(pending) = journal.pending.take() {
            if pending
                .writes
                .iter()
                .all(|w| files::contents(&w.file.path).is_ok_and(|s| s == w.next))
            {
                journal.records.insert(pending.client, pending.record);
            } else {
                rollback(&pending.writes)?;
                journal.records.entry(pending.client).or_insert_with(|| {
                    let mut record = pending.record;
                    record.files.clear();
                    record
                });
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
        if plan.writes.is_empty() {
            save_key()?;
            self.records.insert(client, record);
            return files::save(self);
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
        self.records.insert(client, pending.record);
        files::save(self)
    }
}

fn rollback(writes: &[Write]) -> Result<(), Error> {
    let mut errors = Vec::new();
    for write in writes.iter().rev() {
        let result = files::read(&write.file.path).and_then(|now| {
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

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Entry {
    pub path: PathBuf,
    link: Option<PathBuf>,
    format: Format,
    mode: Option<u32>,
    original: Option<String>,
    pub written: String,
    change: String,
}

impl Entry {
    pub fn state(&self) -> ClientFile {
        let mut result = self.preview();
        let current = files::contents(&self.path).and_then(|text| {
            if text.as_ref() == Some(&self.written) {
                return Ok(ClientStatus::Current);
            }
            if let Some(text) = text {
                self.format.parse(&text)?;
            }
            Ok(ClientStatus::Changed)
        });
        match current {
            Ok(status) => result.status = status,
            Err(error) => {
                result.status = ClientStatus::Unreadable;
                result.message = Some(error.message);
            }
        }
        result
    }

    fn preview(&self) -> ClientFile {
        ClientFile {
            path: self.path.display().to_string(),
            change: self.change.clone(),
            status: ClientStatus::Current,
            message: None,
        }
    }

    fn original(&self, file: &files::ClientFile) -> Result<(Option<String>, Option<u32>), Error> {
        let Some(source) = &file.source else {
            return Ok((None, None));
        };
        if *source == self.written {
            return Ok((self.original.clone(), self.mode));
        }
        let merged =
            settings::restore(self.format, self.original.as_deref(), &self.written, source)
                .map_err(|e| settings::explain(&file.path, e))?;
        Ok((merged, file.mode))
    }

    pub fn undo(&self) -> Result<(), Error> {
        if let Some(path) = &self.link
            && !path.is_symlink()
        {
            let replacement = files::read(path)?;
            if self.copied(&replacement) {
                let (source, mode) = self.original(&replacement)?;
                replacement.replace(source.as_deref(), mode)?;
            }
        }
        let file = files::read(&self.path)?;
        let (source, mode) = self.original(&file)?;
        file.replace(source.as_deref(), mode)
    }

    // ZCode can atomically replace the leaf symlink while normalizing a
    // provider list. Only touch its detached copy if it still has our key.
    fn copied(&self, file: &files::ClientFile) -> bool {
        self.format == Format::Json
            && self.link.as_ref() == Some(&file.path)
            && file.source.as_deref().is_some_and(|text| {
                super::zcode::has_copy(self.original.as_deref(), &self.written, text)
            })
    }
}

pub(super) struct Target {
    pub file: files::ClientFile,
    link: Option<PathBuf>,
    format: Format,
    original: Option<String>,
    mode: Option<u32>,
    pub data: Value,
}

impl Target {
    pub fn open(path: &Path, format: Format, previous: &[Entry]) -> Result<Self, Error> {
        let file = files::read(path)?;
        let (original, mode) = match previous
            .iter()
            .find(|e| e.path == file.path || e.copied(&file))
        {
            Some(entry) => entry.original(&file)?,
            None => (file.source.clone(), file.mode),
        };
        let data = format
            .parse(original.as_deref().unwrap_or_default())
            .map_err(|e| settings::explain(path, e))?;
        Ok(Self {
            file,
            link: path.is_symlink().then(|| path.to_owned()),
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

    pub fn add(
        &mut self,
        target: Target,
        patch: Value,
        token: &str,
        description: Option<String>,
    ) -> Result<(), Error> {
        let Target {
            file,
            link,
            format,
            original,
            mode,
            ..
        } = target;
        self.sources.update(serde_json::to_vec(&file).unwrap());
        let path = file.path.clone();
        if self.files.iter().any(|e| e.path == path) {
            return Err(invalid("Two settings files point to the same file."));
        }
        if format == Format::Private && original.is_some() {
            return Err(edit::error(
                ErrorCode::AlreadyExists,
                format!(
                    "{} already exists. Move it aside and try again.",
                    path.display()
                ),
            ));
        }
        let mut written = format
            .apply(original.as_deref().unwrap_or_default(), &patch)
            .map_err(|e| settings::explain(&path, e))?;
        if format == Format::Toml
            && let Some(current) = file.source.as_ref()
            && current != &written
            && format.parse(current)? == format.parse(&written)?
        {
            written.clone_from(current);
        }
        let mut change = String::new();
        if let Some(description) = description {
            change = description;
        } else if format == Format::Private {
            change = written.replace(token, "***");
        } else {
            describe(&mut change, "", &patch, token);
        }
        if file.source.as_ref() != Some(&written) || file.mode.is_some_and(|m| m != 0o600) {
            self.writes.push(Write {
                file,
                next: Some(written.clone()),
                mode: Some(0o600),
            });
        }
        self.files.push(Entry {
            path,
            link,
            format,
            original,
            mode,
            written,
            change,
        });
        Ok(())
    }

    pub fn remove_obsolete(&mut self, previous: &[Entry]) -> Result<(), Error> {
        for entry in previous {
            if self.files.iter().any(|e| e.path == entry.path) {
                continue;
            }
            let file = files::read(&entry.path)?;
            self.sources.update(serde_json::to_vec(&file).unwrap());
            let (next, mode) = entry.original(&file)?;
            let mut undo = entry.preview();
            undo.change = undo
                .change
                .lines()
                .map(|s| format!("- {}\n", s.trim_start_matches("+ ")))
                .collect();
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
        let text = if prefix.ends_with("ANTHROPIC_CUSTOM_HEADERS") {
            "\"Authorization: Bearer ***\"".into()
        } else if prefix == "openai_base_url"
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
            value.to_string().replace(token, "***")
        };
        out.push_str(&format!("+ {prefix} = {text}\n"));
    }
}
