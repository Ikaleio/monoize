mod claude;
mod codex;
mod files;

use monoize_control::{ClientConnection, ClientKind, ClientState, Error, ErrorCode};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

pub(super) struct Gateway<'a> {
    pub base_url: &'a str,
    pub key: Option<&'a str>,
}

impl Gateway<'_> {
    fn token(&self) -> &str {
        // A credential keeps clients from forwarding personal logins to an open gateway.
        self.key.unwrap_or("monoize-local")
    }
}

static LOCK: Mutex<()> = Mutex::new(());
type Journal = HashMap<ClientKind, Record>;

#[derive(Serialize, Deserialize)]
struct Record {
    path: PathBuf,
    mode: Option<u32>,
    original: Option<String>,
    written: Option<String>,
    next: Option<String>,
}

fn invalid(message: &str) -> Error {
    Error {
        code: ErrorCode::Invalid,
        message: message.into(),
    }
}

// Normalize before parsing so that restoring CRLF never doubles a carriage return
// inside a multiline TOML value. The journal always holds the untouched bytes.
fn body(source: &str) -> Cow<'_, str> {
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    if text.contains("\r\n") {
        text.replace("\r\n", "\n").into()
    } else {
        text.into()
    }
}

fn formatted(source: &str, mut text: String) -> String {
    if source.contains("\r\n") {
        text = text.replace('\n', "\r\n");
    }
    if source.starts_with('\u{feff}') {
        text.insert(0, '\u{feff}');
    }
    text
}

fn journal() -> Result<Journal, Error> {
    let mut records = files::journal()?;
    let mut pending = false;
    for record in records.values_mut() {
        if let Some(next) = record.next.take() {
            pending = true;
            // A rename is atomic, but the user may have edited the new file before recovery.
            if files::contents(&record.path)? != record.written {
                record.written = Some(next);
            }
        }
    }
    if pending {
        records.retain(|_, r| r.written != r.original);
        files::save(&records)?;
    }
    Ok(records)
}

pub(super) fn states(gateway: Option<&Gateway<'_>>) -> Vec<ClientState> {
    let _guard = LOCK.lock().expect("client settings lock poisoned");
    let records = journal();
    [ClientKind::ClaudeCode, ClientKind::Codex]
        .into_iter()
        .map(|client| {
            let path = files::config(client);
            let installed = files::installed(client, path.as_deref().ok());
            let config_path = path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let connection = path
                .and_then(|path| {
                    let record = records.as_ref().map_err(Clone::clone)?.get(&client);
                    let file = files::read(&path)?;
                    if record.is_some_and(|r| r.path != file.path) {
                        return Ok(ClientConnection::Changed);
                    }
                    let written = record.and_then(|r| r.written.as_deref());
                    let source = file.source.as_deref().unwrap_or_default();
                    match client {
                        ClientKind::ClaudeCode => claude::state(source, written, gateway),
                        ClientKind::Codex => codex::state(source, written, gateway),
                    }
                })
                .unwrap_or_else(|e| ClientConnection::Unreadable { message: e.message });
            ClientState {
                client,
                installed,
                config_path,
                connection,
            }
        })
        .collect()
}

// Reconnect first undoes the prior connection in memory, preserving intervening user edits.
fn disconnected<'a>(
    client: ClientKind,
    file: &'a files::ClientFile,
    record: Option<&'a Record>,
) -> Result<(Option<Cow<'a, str>>, Option<u32>), Error> {
    let Some(record) = record else {
        return Ok((file.source.as_deref().map(Cow::Borrowed), file.mode));
    };
    if file.source == record.written {
        return Ok((record.original.as_deref().map(Cow::Borrowed), record.mode));
    }
    let Some(current) = file.source.as_deref() else {
        return Ok((None, None));
    };
    let written = record.written.as_deref().unwrap_or_default();
    let original = record.original.as_deref();
    let merged = match client {
        ClientKind::ClaudeCode => claude::restore(current, written, original)?,
        ClientKind::Codex => codex::restore(current, written, original)?,
    };
    // A hand edit may contain a new secret. Never widen permissions on a merged file.
    Ok((merged.map(Cow::Owned), file.mode))
}

pub(super) fn connect(
    gateway: &Gateway<'_>,
    client: ClientKind,
    model: &str,
    small_model: Option<&str>,
) -> Result<(), Error> {
    let model = model.trim();
    if model.is_empty() {
        return Err(invalid("Choose a model before connecting."));
    }
    let _guard = LOCK.lock().expect("client settings lock poisoned");
    let mut records = journal()?;
    let file = files::read(&files::config(client)?)?;
    let mut prior = records.remove(&client);
    if let Some(old) = prior.take_if(|r| r.path != file.path) {
        restore(client, old)?;
        files::save(&records)?;
    }
    let (original, mode) = disconnected(client, &file, prior.as_ref())?;
    let text = original.as_deref().unwrap_or_default();
    let next = match client {
        ClientKind::ClaudeCode => claude::connect(text, gateway, model, small_model)?,
        ClientKind::Codex => codex::connect(text, gateway, model)?,
    };
    let written = prior.as_ref().map_or(&file.source, |r| &r.written);
    if written == &file.source && written.as_ref() == Some(&next) {
        return Ok(());
    }
    records.insert(
        client,
        Record {
            path: file.path.clone(),
            mode,
            original: original.map(Cow::into_owned),
            written: written.clone(),
            next: Some(next),
        },
    );
    files::save(&records)?;
    let mode = gateway.key.map(|_| 0o600).or(file.mode);
    if let Err(error) = file.replace(records[&client].next.as_deref(), mode) {
        records.remove(&client);
        if let Some(old) = prior {
            records.insert(client, old);
        }
        files::save(&records)?;
        return Err(error);
    }
    let record = records.get_mut(&client).unwrap();
    record.written = record.next.take();
    files::save(&records)
}

pub(super) fn disconnect(client: ClientKind) -> Result<(), Error> {
    let _guard = LOCK.lock().expect("client settings lock poisoned");
    let mut records = journal()?;
    if let Some(record) = records.remove(&client) {
        restore(client, record)?;
        files::save(&records)?;
    }
    Ok(())
}

fn restore(client: ClientKind, record: Record) -> Result<(), Error> {
    let file = files::read(&record.path)?;
    let (text, mode) = disconnected(client, &file, Some(&record))?;
    file.replace(text.as_deref(), mode)
}
