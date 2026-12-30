use crate::{preferences::Preferences, service, terminal};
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
    LaunchClient {
        client: ClientKind,
    },
    #[cfg(target_os = "macos")]
    LaunchApp {
        client: ClientKind,
        app: monoize_control::ClientAppKind,
    },
    ClientCommand {
        client: ClientKind,
    },
    OpenConfig(Option<ConfigFile>),
    SavePreferences(Preferences),
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ConfigFile {
    Service {},
    Client { client: ClientKind, path: String },
}

pub enum Outcome {
    Done,
    Command(String),
    Preferences(Preferences),
}

#[derive(Serialize)]
pub struct Failure {
    code: &'static str,
    message: String,
}

impl Failure {
    #[cfg(target_os = "macos")]
    pub fn running(name: &str) -> Self {
        Self {
            code: "app_running",
            message: name.into(),
        }
    }
    pub fn offline(error: impl ToString) -> Self {
        Self {
            code: "offline",
            message: error.to_string(),
        }
    }

    pub fn other(error: impl ToString) -> Self {
        Self {
            code: "other",
            message: error.to_string(),
        }
    }
}

pub fn run(
    command: Shell,
    window: &tao::window::Window,
) -> std::pin::Pin<Box<dyn Future<Output = Result<Outcome, Failure>> + Send>> {
    match command {
        Shell::Ready => Box::pin(std::future::ready(Ok(Outcome::Done))),
        #[cfg(target_os = "macos")]
        Shell::LaunchApp { client, app } => Box::pin(async move {
            crate::apps::launch(client, app)
                .await
                .map(|_| Outcome::Done)
        }),
        Shell::LaunchClient { client } => {
            let result = terminal::choose(client, window);
            Box::pin(async move { result.await.map(|_| Outcome::Done) })
        }
        Shell::ClientCommand { client } => {
            Box::pin(async move { terminal::copy(client).map(Outcome::Command) })
        }
        Shell::Install => Box::pin(async {
            tokio::task::spawn_blocking(install)
                .await
                .map_err(Failure::other)??;
            service::reconnect().await;
            Ok(Outcome::Done)
        }),
        Shell::SavePreferences(prefs) => Box::pin(async move {
            tokio::task::spawn_blocking(move || prefs.save())
                .await
                .map_err(Failure::other)?
                .map_err(Failure::other)?;
            Ok(Outcome::Preferences(prefs))
        }),
        Shell::OpenConfig(params) => Box::pin(async move {
            let path = service::file(params.unwrap_or(ConfigFile::Service {})).await?;
            if !path.is_absolute() {
                return Err(Failure::other("Invalid config file path"));
            }
            tokio::task::spawn_blocking(move || open::that(path))
                .await
                .map_err(Failure::other)?
                .map_err(Failure::other)?;
            Ok(Outcome::Done)
        }),
    }
}

pub fn engine_path() -> Result<std::path::PathBuf, Failure> {
    let path = env::current_exe()
        .map_err(Failure::other)?
        .with_file_name(format!("monoize-lite{}", env::consts::EXE_SUFFIX));
    if !path.is_file() {
        return Err(Failure {
            code: "missing_command",
            message: path.display().to_string(),
        });
    }
    Ok(path)
}

pub fn owns_engine(running: &std::path::Path) -> bool {
    engine_path().is_ok_and(|path| {
        #[cfg(windows)]
        {
            path.as_os_str().eq_ignore_ascii_case(running.as_os_str())
        }
        #[cfg(unix)]
        {
            path == running
        }
    })
}

pub fn engine_command(path: &std::path::Path) -> Command {
    let command = Command::new(path);
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt;
        let mut command = command;
        command.creation_flags(0x08000000);
        command
    };
    command
}

fn engine(argument: &str) -> Result<String, Failure> {
    let path = engine_path()?;
    let output = engine_command(&path)
        .arg(argument)
        .output()
        .map_err(|e| Failure::other(format!("{}: {e}", path.display())))?;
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
    #[cfg(target_os = "macos")]
    {
        // launchd records an absolute path, even when upgrading an existing service.
        use crate::preferences::Language;
        let path = env::current_exe().map_err(Failure::other)?;
        if path.starts_with("/Volumes")
            || path
                .components()
                .any(|p| p.as_os_str() == "AppTranslocation")
        {
            let language = Preferences::load().unwrap_or_default().language.resolved();
            return Err(Failure::other(match language {
                Language::Chinese => "请先将 Monoize 移到“应用程序”文件夹，再从那里打开它。",
                Language::Traditional => "請先將 Monoize 移到「應用程式」檔案夾，再從那裡打開它。",
                Language::Japanese => {
                    "先に Monoize を「アプリケーション」フォルダに移して、そこから開いてください。"
                }
                _ => "Move Monoize to Applications first, then open it there.",
            }));
        }
    }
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
