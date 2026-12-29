use crate::{preferences::Preferences, service};
use monoize_control::ClientKind;
use serde::{Deserialize, Serialize};
use std::{env, path::PathBuf, process::Command};

#[derive(Deserialize)]
#[serde(
    tag = "method",
    content = "params",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Shell {
    Ready,
    Install,
    OpenConfig(Option<ConfigFile>),
    SavePreferences(Preferences),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigFile {
    client: Option<ClientKind>,
}

#[derive(Serialize)]
pub struct Failure {
    code: &'static str,
    message: String,
}

impl Failure {
    pub fn other(error: impl ToString) -> Self {
        Self {
            code: "other",
            message: error.to_string(),
        }
    }
}

pub async fn run(command: Shell) -> Result<Option<Preferences>, Failure> {
    match command {
        Shell::Ready => Ok(None),
        Shell::Install => {
            tokio::task::spawn_blocking(install)
                .await
                .map_err(Failure::other)??;
            Ok(None)
        }
        Shell::SavePreferences(prefs) => {
            tokio::task::spawn_blocking(move || prefs.save())
                .await
                .map_err(Failure::other)?
                .map_err(Failure::other)?;
            Ok(Some(prefs))
        }
        Shell::OpenConfig(params) => {
            let path = service::file(params.and_then(|p| p.client))
                .await
                .map_err(Failure::other)?;
            if !path.is_absolute() {
                return Err(Failure::other("Invalid config file path"));
            }
            tokio::task::spawn_blocking(move || open::that(path))
                .await
                .map_err(Failure::other)?
                .map_err(Failure::other)?;
            Ok(None)
        }
    }
}

fn executable() -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        dirs.push(dir.to_owned());
    }
    if let Some(home) = env::home_dir() {
        for bin in [".local/bin", ".cargo/bin", ".bun/bin", "bin"] {
            dirs.push(home.join(bin));
        }
    }
    #[cfg(unix)]
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    #[cfg(windows)]
    if let Some(data) = env::var_os("APPDATA") {
        dirs.push(PathBuf::from(data).join("npm"));
    }
    if let Some(path) = env::var_os("PATH") {
        dirs.extend(env::split_paths(&path).filter(|dir| dir.is_absolute()));
    }
    let name = format!("monoize{}", env::consts::EXE_SUFFIX);
    dirs.into_iter()
        .map(|dir| dir.join(&name))
        .find(|path| path.is_file())
}

fn install() -> Result<(), Failure> {
    let exe = executable().ok_or(Failure {
        code: "missing_command",
        message: "Install monoize or put it beside this app.".into(),
    })?;
    let output = Command::new(exe)
        .args(["lite", "install"])
        .output()
        .map_err(Failure::other)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(Failure::other(format!(
            "monoize lite install ({}): {} {}",
            output.status,
            stderr.trim(),
            stdout.trim()
        )));
    }
    Ok(())
}
