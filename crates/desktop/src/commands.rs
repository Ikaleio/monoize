use crate::{preferences::Preferences, service};
use monoize_control::ClientKind;
use serde::{Deserialize, Serialize};
use std::{env, process::Command};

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

fn engine(argument: &str) -> Result<String, Failure> {
    let path = env::current_exe()
        .map_err(Failure::other)?
        .with_file_name(format!("monoize-lite{}", env::consts::EXE_SUFFIX));
    let output = Command::new(&path)
        .arg(argument)
        .output()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Failure {
                    code: "missing_command",
                    message: path.display().to_string(),
                }
            } else {
                Failure::other(format!("{}: {error}", path.display()))
            }
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        return Err(Failure::other(format!(
            "{} {argument} ({}): {} {}",
            path.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim(),
            stdout.trim()
        )));
    }
    Ok(stdout.trim().to_owned())
}

fn install() -> Result<(), Failure> {
    engine("install").map(|_| ())
}

pub async fn update(running: String) -> Result<(), Failure> {
    tokio::task::spawn_blocking(move || {
        let bundled = engine("--version")?;
        if bundled.is_empty() {
            return Err(Failure::other("monoize-lite --version returned no version"));
        }
        if running != bundled {
            install()?;
        }
        Ok(())
    })
    .await
    .map_err(Failure::other)?
}
