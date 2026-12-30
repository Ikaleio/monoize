//! The bundled gateway verifies releases. Only its output can supply paths to installers.
use crate::{Action, Proxy, commands};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

#[cfg(target_os = "macos")]
mod macos;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Check,
    Install { version: String },
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum State {
    Idle,
    Checking {
        automatic: bool,
    },
    Current,
    Available {
        version: String,
        download: Option<String>,
    },
    Downloading {
        percent: u64,
    },
    Installing,
    Restarting,
    Failed {
        reason: &'static str,
    },
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Reply {
    Current,
    Unavailable,
    Disabled,
    Available {
        version: String,
        download_url: String,
        format: Option<String>,
    },
    Progress {
        received: u64,
        size: u64,
    },
    Downloaded {
        path: PathBuf,
        version: String,
        format: Option<String>,
    },
}

type Result<T> = std::result::Result<T, &'static str>;

/// Lite also serializes and caches daily checks shared with its CLI across restarts.
pub async fn schedule(proxy: Proxy) {
    while proxy.send_event(Action::DailyCheck).is_ok() {
        tokio::time::sleep(Duration::from_secs(86400)).await;
    }
}

impl State {
    fn busy(&self) -> bool {
        matches!(
            self,
            Self::Checking { .. } | Self::Downloading { .. } | Self::Installing | Self::Restarting
        )
    }

    pub fn daily(&mut self, proxy: &Proxy) {
        if !self.busy() {
            *self = Self::Checking { automatic: true };
            run(proxy.clone(), true, None);
        }
    }

    pub fn request(&mut self, request: Request, proxy: &Proxy) {
        match request {
            Request::Check if !self.busy() => {
                *self = Self::Checking { automatic: false };
                run(proxy.clone(), false, None);
            }
            Request::Install { version } if matches!(self, Self::Available { version: offered, download: None } if *offered == version) =>
            {
                *self = Self::Downloading { percent: 0 };
                run(proxy.clone(), false, Some(version));
            }
            _ => {}
        }
    }
}

fn report(proxy: &Proxy, state: State) {
    _ = proxy.send_event(Action::UpdateState(state));
}

fn run(proxy: Proxy, automatic: bool, install: Option<String>) {
    tokio::task::spawn_blocking(move || {
        let state = match execute(&proxy, automatic, install.as_deref()) {
            Ok(state) => state,
            Err(_) if automatic => State::Idle,
            Err(reason) => State::Failed { reason },
        };
        report(&proxy, state);
    });
}

fn execute(proxy: &Proxy, automatic: bool, install: Option<&str>) -> Result<State> {
    let engine = commands::engine_path().map_err(|_| "io")?;
    let mut command = commands::engine_command(&engine);
    command.args(["update", "--desktop"]);
    if let Some(version) = install {
        command.args(["--download", version]);
    } else {
        command.arg(if automatic { "--daily" } else { "--check" });
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "io")?;
    let mut result = None;
    let mut percent = 0;
    for line in BufReader::new(child.stdout.take().expect("piped stdout")).lines() {
        let Ok(line) = line else { break };
        match serde_json::from_str(&line) {
            Ok(Reply::Progress { received, size }) if size > 0 && received <= size => {
                let next = received.saturating_mul(100) / size;
                if next != percent {
                    percent = next;
                    report(proxy, State::Downloading { percent });
                }
            }
            reply => result = reply.ok(),
        }
    }
    let output = child.wait_with_output().map_err(|_| "io")?;
    if !output.status.success() {
        return Err(match String::from_utf8_lossy(&output.stderr).trim() {
            "network" => "network",
            "signature" | "integrity" | "manifest" => "verification",
            "config" => "config",
            "unavailable" => "unavailable",
            _ => "io",
        });
    }
    match (install, result) {
        (None, Some(Reply::Current)) => Ok(State::Current),
        (None, Some(Reply::Disabled)) => Ok(State::Idle),
        (None, Some(Reply::Unavailable)) => Err("unavailable"),
        (
            None,
            Some(Reply::Available {
                version,
                download_url,
                format,
            }),
        ) => {
            let download = (!can_install(format.as_deref())).then_some(download_url);
            Ok(State::Available { version, download })
        }
        (
            Some(requested),
            Some(Reply::Downloaded {
                path,
                version,
                format,
            }),
        ) if version == requested => {
            report(proxy, State::Installing);
            let result = apply(proxy, &path, &version, format.as_deref());
            discard(&path);
            result
        }
        _ => Err("verification"),
    }
}

fn discard(path: &Path) {
    let _ = std::fs::remove_file(path);
    if let Some(dir) = path.parent() {
        let _ = std::fs::remove_dir(dir);
    }
}

#[cfg(target_os = "linux")]
fn manager(format: Option<&str>) -> Option<(&'static str, &'static str)> {
    match format {
        Some("deb") => Some(("/usr/bin/dpkg", "--install")),
        Some("rpm") => Some(("/usr/bin/rpm", "--upgrade")),
        _ => None,
    }
}

fn can_install(_format: Option<&str>) -> bool {
    #[cfg(windows)]
    {
        true
    }
    #[cfg(target_os = "macos")]
    {
        macos::destination().is_some()
    }
    #[cfg(target_os = "linux")]
    {
        Path::new("/usr/bin/pkexec").is_file()
            && manager(_format).is_some_and(|(bin, _)| Path::new(bin).is_file())
    }
}

#[cfg(unix)]
fn apply(proxy: &Proxy, path: &Path, _version: &str, _format: Option<&str>) -> Result<State> {
    use std::{os::unix::process::CommandExt, process::Command};
    // Resolve before a package manager unlinks the running executable on Linux.
    let exe = std::env::current_exe().map_err(|_| "io")?;
    #[cfg(target_os = "macos")]
    macos::replace(path, _version).map_err(|_| "install")?;
    #[cfg(target_os = "linux")]
    {
        let (tool, arg) = manager(_format).ok_or("unavailable")?;
        let status = Command::new("/usr/bin/pkexec")
            .args([tool, arg])
            .arg(path)
            .status()
            .map_err(|_| "install")?;
        if !status.success() {
            return Err(if matches!(status.code(), Some(126 | 127)) {
                "permission"
            } else {
                "install"
            });
        }
    }
    discard(path);
    report(proxy, State::Restarting);
    // exec closes the old listener before the replacement claims the single-instance socket.
    let _ = Command::new(exe).exec();
    Err("restart")
}

#[cfg(windows)]
fn apply(proxy: &Proxy, path: &Path, _version: &str, _format: Option<&str>) -> Result<State> {
    let powershell = PathBuf::from(std::env::var_os("SystemRoot").ok_or("io")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    // Setup closes this process. Its independent parent removes the temporary installer.
    let script = r#"$ErrorActionPreference='Stop'
$file=$env:MONOIZE_SETUP_FILE
Remove-Item Env:MONOIZE_SETUP_FILE
$p=Start-Process -FilePath $file -ArgumentList '/S' -PassThru
$p.WaitForExit()
Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue
[IO.Directory]::Delete([IO.Path]::GetDirectoryName($file))
exit $p.ExitCode"#;
    let mut child = commands::engine_command(&powershell)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("MONOIZE_SETUP_FILE", path)
        .spawn()
        .map_err(|_| "install")?;
    report(proxy, State::Restarting);
    child.wait().map_err(|_| "install")?;
    // A successful swap never returns to the old instance.
    Err("install")
}
