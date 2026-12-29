use super::{Journal, invalid};
use crate::{
    edit::{Error, ErrorCode},
    files::resolve,
};
use monoize_control::config_dir;
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::{env, fs};

const NO_HOME: &str = "Set an absolute home directory for the current user.";

pub(super) fn home() -> Result<PathBuf, Error> {
    env::home_dir()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| invalid(NO_HOME))
}

pub(super) fn directory(variable: &str, fallback: &str) -> Result<PathBuf, Error> {
    let Some(dir) = env::var_os(variable).filter(|v| !v.is_empty()) else {
        return Ok(home()?.join(fallback));
    };
    let dir = PathBuf::from(dir);
    if !dir.is_absolute() {
        return Err(invalid(format!("Set {variable} to an absolute directory.")));
    }
    Ok(dir)
}

pub(super) fn private(name: &str) -> Result<PathBuf, Error> {
    let dir = config_dir()
        .ok_or_else(|| invalid(NO_HOME))?
        .join("clients");
    no_link(&dir)?;
    Ok(dir.join(name))
}

fn create_dir(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.recursive(true).create(path)
}

pub(super) fn lock() -> Result<fs::File, Error> {
    let file = journal_path()?.with_extension("lock");
    no_link(&file)?;
    create_dir(file.parent().unwrap()).map_err(|e| failure(&file, e))?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&file)
        .map_err(|e| failure(&file, e))?;
    lock.lock().map_err(|e| failure(&file, e))?;
    Ok(lock)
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

// Only user-supplied settings paths may follow a leaf symlink, via read().
pub(super) fn no_link(path: &Path) -> Result<(), Error> {
    if path.is_symlink()
        || path
            .parent()
            .is_some_and(|dir| dir.ends_with("clients") && dir.is_symlink())
    {
        return Err(invalid(format!(
            "Move the symlink at {} before using this private file.",
            path.display()
        )));
    }
    Ok(())
}

pub(super) fn leaf(path: &Path) -> Result<PathBuf, Error> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("Expected a settings file path."))?;
    Ok(resolve(parent).map_err(|e| failure(path, e))?.join(
        path.file_name()
            .ok_or_else(|| invalid("Expected a file name."))?,
    ))
}

pub(super) fn owned(path: &Path) -> Result<ClientFile, Error> {
    no_link(path)?;
    read_file(leaf(path)?)
}

pub(super) fn contents(path: &Path) -> Result<Option<String>, Error> {
    no_link(path)?;
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(failure(path, e)),
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct ClientFile {
    pub path: PathBuf,
    pub source: Option<String>,
    pub mode: Option<u32>,
}

pub(super) fn read(path: &Path) -> Result<ClientFile, Error> {
    read_file(resolve(path).map_err(|e| failure(path, e))?)
}

fn read_file(path: PathBuf) -> Result<ClientFile, Error> {
    no_link(&path)?;
    if path.to_str().is_none() {
        return Err(invalid(format!(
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
    pub fn check_writable(&self) -> Result<(), Error> {
        if self.mode.is_some_and(|m| m & 0o200 == 0)
            || cfg!(windows)
                && self
                    .path
                    .metadata()
                    .is_ok_and(|m| m.permissions().readonly())
        {
            return Err(invalid(format!(
                "{} is read-only. Make it writable before changing client settings.",
                self.path.display()
            )));
        }
        Ok(())
    }

    pub fn replace(&self, updated: Option<&str>, mode: Option<u32>) -> Result<(), Error> {
        if self.source.as_deref() == updated
            && (updated.is_none() || mode.is_none() || self.mode == mode || cfg!(windows))
        {
            return Ok(());
        }
        self.check_writable()?;
        if contents(&self.path)? != self.source {
            return Err(crate::edit::stale());
        }
        write(
            &self.path,
            updated.map(str::as_bytes),
            mode.unwrap_or(0o600),
        )
        .map_err(|e| failure(&self.path, e))
    }
}

pub(super) fn remove_owned(path: &Path) -> Result<(), Error> {
    if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(failure(path, io::ErrorKind::IsADirectory.into()));
    }
    no_link(path)?;
    write(path, None, 0o600).map_err(|e| failure(path, e))
}

pub(super) fn write(path: &Path, bytes: Option<&[u8]>, mode: u32) -> io::Result<()> {
    let Some(bytes) = bytes else {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    };
    let dir = path.parent().ok_or(io::ErrorKind::NotFound)?;
    create_dir(dir)?;
    #[cfg(unix)]
    let parent = fs::File::open(dir)?;
    #[cfg(not(unix))]
    let _ = mode;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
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
        return Ok(Journal::default());
    };
    serde_json::from_str(&text).map_err(|_| invalid(format!(
        "Cannot read {}. Fix the file or move it aside and restore the previous client settings manually.",path.display()
    )))
}

pub(super) fn save(journal: &Journal) -> Result<(), Error> {
    let path = journal_path()?;
    no_link(&path)?;
    let bytes =
        (!journal.is_empty()).then(|| serde_json::to_vec(journal).expect("client paths are UTF-8"));
    if bytes
        .as_ref()
        .is_some_and(|b| fs::read(&path).is_ok_and(|old| &old == b))
    {
        return Ok(());
    }
    write(&path, bytes.as_deref(), 0o600).map_err(|e| failure(&path, e))
}
