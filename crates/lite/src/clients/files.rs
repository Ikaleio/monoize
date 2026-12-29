use super::super::files::resolve;
use super::{Journal, invalid};
use crate::edit::{Error, ErrorCode};
use monoize_control::{ClientKind, config_dir};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::{env, fs};

const NO_HOME: &str = "Set an absolute home directory for the current user.";

pub(super) fn config(client: ClientKind) -> Result<PathBuf, Error> {
    let (variable, folder, name) = match client {
        ClientKind::ClaudeCode => ("CLAUDE_CONFIG_DIR", ".claude", "settings.json"),
        ClientKind::Codex => ("CODEX_HOME", ".codex", "config.toml"),
    };
    if let Some(dir) = env::var_os(variable).filter(|v| !v.is_empty()) {
        let dir = PathBuf::from(dir);
        if !dir.is_absolute() {
            return Err(invalid(&format!(
                "Set {variable} to an absolute directory."
            )));
        }
        return Ok(dir.join(name));
    }
    let home = env::home_dir()
        .filter(|h| h.is_absolute())
        .ok_or_else(|| invalid(NO_HOME))?;
    Ok(home.join(folder).join(name))
}

pub(super) fn installed(client: ClientKind, path: Option<&Path>) -> bool {
    if path.and_then(Path::parent).is_some_and(Path::is_dir) {
        return true;
    }
    let name = match client {
        ClientKind::ClaudeCode => "claude",
        ClientKind::Codex => "codex",
    };
    let contains = |dir: &Path| {
        let bin = dir.join(name);
        #[cfg(windows)]
        return ["exe", "cmd", "bat"]
            .iter()
            .any(|ext| bin.with_extension(ext).is_file());
        #[cfg(unix)]
        bin.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    let user = [
        ".local/bin",
        "bin",
        ".npm-global/bin",
        ".bun/bin",
        ".volta/bin",
    ];
    if env::home_dir().is_some_and(|h| user.iter().any(|p| contains(&h.join(p)))) {
        return true;
    }
    #[cfg(windows)]
    if env::var_os("APPDATA").is_some_and(|p| contains(&PathBuf::from(p).join("npm")))
        || env::home_dir().is_some_and(|h| contains(&h.join("scoop/shims")))
    {
        return true;
    }
    #[cfg(unix)]
    if [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/home/linuxbrew/.linuxbrew/bin",
    ]
    .iter()
    .any(|p| contains(Path::new(p)))
    {
        return true;
    }
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .any(|p| p.is_absolute() && contains(&p))
}

fn failure(path: &Path, error: io::Error) -> Error {
    let action = match error.kind() {
        io::ErrorKind::InvalidData => "Save the file as UTF-8 and try again.",
        io::ErrorKind::StorageFull => "Free some disk space and try again.",
        io::ErrorKind::IsADirectory => "Move this folder aside to make room for the file.",
        _ => "Check the path and your permissions on the file and its folder.",
    };
    Error {
        code: ErrorCode::File,
        message: format!("Cannot access {}: {error}. {action}", path.display()),
    }
}

pub(super) fn contents(path: &Path) -> Result<Option<String>, Error> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(failure(path, e)),
    }
}

#[derive(Default)]
pub(super) struct ClientFile {
    pub path: PathBuf,
    pub source: Option<String>,
    pub mode: Option<u32>,
}

pub(super) fn read(path: &Path) -> Result<ClientFile, Error> {
    let path = resolve(path).map_err(|e| failure(path, e))?;
    if path.to_str().is_none() {
        return Err(invalid(&format!(
            "Use a UTF-8 name for {} and its folders.",
            path.display()
        )));
    }
    let file = match fs::File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(ClientFile {
                path,
                ..Default::default()
            });
        }
        Err(e) => return Err(failure(&path, e)),
    };
    let fail = |e| failure(&path, e);
    #[cfg(unix)]
    let mode = Some(file.metadata().map_err(fail)?.permissions().mode() & 0o777);
    #[cfg(windows)]
    let mode = None;
    let source = Some(io::read_to_string(file).map_err(fail)?);
    Ok(ClientFile { path, source, mode })
}

impl ClientFile {
    pub fn replace(&self, updated: Option<&str>, mode: Option<u32>) -> Result<(), Error> {
        if self.source.as_deref() == updated {
            return Ok(());
        }
        if contents(&self.path)? != self.source {
            return Err(invalid(
                "The client settings changed. Review the file and try again.",
            ));
        }
        write(
            &self.path,
            updated.map(str::as_bytes),
            mode.unwrap_or(0o600),
        )
        .map_err(|e| failure(&self.path, e))
    }
}

fn write(path: &Path, bytes: Option<&[u8]>, mode: u32) -> io::Result<()> {
    let Some(bytes) = bytes else {
        return fs::remove_file(path);
    };
    let dir = path.parent().ok_or(io::ErrorKind::NotFound)?;
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    let parent = fs::File::open(dir)?;
    #[cfg(not(unix))]
    let _ = mode;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.kind())?;
    let file = temp.as_file_mut();
    file.write_all(bytes)?;
    #[cfg(unix)]
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    file.sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    parent.sync_all()?;
    Ok(())
}

fn journal_path() -> Result<PathBuf, Error> {
    Ok(config_dir()
        .ok_or_else(|| invalid(NO_HOME))?
        .join("clients.json"))
}

pub(super) fn journal() -> Result<Journal, Error> {
    let path = journal_path()?;
    let Some(text) = contents(&path)? else {
        return Ok(Journal::new());
    };
    serde_json::from_str(&text).map_err(|_| invalid(&format!(
        "Cannot read {}. Fix the file or move it aside and restore the previous client settings manually.",path.display()
    )))
}

pub(super) fn save(journal: &Journal) -> Result<(), Error> {
    let path = journal_path()?;
    let bytes =
        (!journal.is_empty()).then(|| serde_json::to_vec(journal).expect("client paths are UTF-8"));
    write(&path, bytes.as_deref(), 0o600).map_err(|e| failure(&path, e))
}
