//! Desktop-only payloads and the per-user Lite service address.
mod types;
use std::{io, path::PathBuf};
pub use types::*;

/// The per-user directory of the service's own files.
///
/// It ignores `XDG_CONFIG_HOME`: an app opened from the desktop does not see variables set in a
/// shell, and both must find the same service.
pub fn config_dir() -> Option<PathBuf> {
    std::env::home_dir()
        .filter(|home| home.is_absolute())
        .map(|home| home.join(".config").join("monoize"))
}

/// The address of this user's service.
#[cfg(unix)]
pub fn endpoint() -> io::Result<PathBuf> {
    // The directory above may be readable by others, so the socket has its own private one.
    config_dir()
        .map(|dir| dir.join("run").join("lite.sock"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))
}

/// The address of this user's service.
#[cfg(windows)]
pub fn endpoint() -> io::Result<PathBuf> {
    std::env::var("USERNAME")
        .map(|user| PathBuf::from(format!(r"\\.\pipe\monoize-lite-{user}")))
        .map_err(|error| io::Error::new(io::ErrorKind::NotFound, error))
}
