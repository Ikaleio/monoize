use crate::edit::{Error, invalid};
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant, SystemTime},
};

fn paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    #[cfg(unix)]
    if let Some(shell) = env::var_os("SHELL").filter(|p| Path::new(p).is_absolute())
        && let Some(path) = output(&shell, &["-lc", "printf '\\n%s' \"$PATH\""])
        && let Some(last) = path.lines().last()
    {
        paths.extend(env::split_paths(last));
    }
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    if let Some(home) = env::home_dir() {
        paths.extend(
            [
                ".local/bin",
                "bin",
                ".npm-global/bin",
                ".bun/bin",
                ".volta/bin",
                ".opencode/bin",
                ".cargo/bin",
                "scoop/shims",
            ]
            .map(|p| home.join(p)),
        );
    }
    #[cfg(unix)]
    paths.extend(
        [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/bin",
            "/home/linuxbrew/.linuxbrew/bin",
        ]
        .map(PathBuf::from),
    );
    #[cfg(windows)]
    if let Some(dir) = env::var_os("APPDATA") {
        paths.push(PathBuf::from(dir).join("npm"));
    }
    paths.retain(|p| p.is_absolute());
    paths.dedup();
    paths
}

fn output(program: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> Option<String> {
    let mut command = Command::new(program);
    let home;
    if args == ["--version"] {
        home = tempfile::tempdir().ok()?;
        command
            .env("CODEX_HOME", home.path())
            .current_dir(home.path());
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let end = Instant::now() + Duration::from_secs(3);
    while child.try_wait().ok()?.is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let out = child.wait_with_output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub(super) fn program(bin: &str) -> Option<PathBuf> {
    static PATHS: LazyLock<Vec<PathBuf>> = LazyLock::new(paths);
    PATHS.iter().find_map(|dir| {
        let path = dir.join(bin);
        #[cfg(windows)]
        return ["exe", "cmd", "bat"]
            .into_iter()
            .map(|ext| path.with_extension(ext))
            .find(|p| p.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = path.metadata().ok()?;
            (meta.is_file() && meta.permissions().mode() & 0o111 != 0).then_some(path)
        }
    })
}

type Versions = HashMap<PathBuf, (Option<SystemTime>, Option<String>)>;
static VERSIONS: LazyLock<Mutex<Versions>> = LazyLock::new(Default::default);

pub(super) fn version(path: &Path, probe: bool) -> Option<String> {
    let stamp = fs::metadata(path).ok()?.modified().ok();
    let mut versions = VERSIONS.lock().unwrap();
    if let Some((old, value)) = versions.get(path)
        && *old == stamp
    {
        return value.clone();
    }
    if !probe {
        return None;
    }
    let value = output(path, &["--version"]).and_then(|v| {
        v.split(|c: char| !c.is_ascii_digit() && c != '.')
            .find(|s| s.matches('.').count() == 2)
            .map(str::to_owned)
    });
    versions.insert(path.to_owned(), (stamp, value.clone()));
    value
}

pub(super) fn require(bin: &str) -> Result<PathBuf, Error> {
    let path =
        program(bin).ok_or_else(|| invalid(format!("Install {bin} before connecting it.")))?;
    let release = version(&path, true);
    if bin == "opencode" && !release.is_some_and(|v| v.starts_with("2.")) {
        return Err(invalid("Install OpenCode v2 before connecting it."));
    }
    Ok(path)
}

pub(super) fn signed_in(program: &Path, args: &[&str]) -> bool {
    output(program, args).is_some()
}

pub(super) fn apps(
    bin: &str,
    desktop: Option<&str>,
    extension: Option<&str>,
) -> Vec<monoize_control::ClientApp> {
    use monoize_control::{ClientApp, ClientAppKind};
    let path = program(bin);
    let mut apps = vec![ClientApp {
        kind: ClientAppKind::Cli,
        installed: path.is_some(),
        version: path.and_then(|p| version(&p, false)),
    }];
    if let Some(name) = desktop {
        let installed = Path::new("/Applications")
            .join(format!("{name}.app"))
            .is_dir()
            || env::home_dir().is_some_and(|h| h.join(format!("Applications/{name}.app")).is_dir())
            || env::var_os("LOCALAPPDATA").is_some_and(|p| {
                PathBuf::from(p)
                    .join(format!("Programs/{name}/{name}.exe"))
                    .is_file()
            });
        apps.push(ClientApp {
            kind: ClientAppKind::Desktop,
            installed,
            version: None,
        });
    }
    if let (Some(prefix), Some(home)) = (extension, env::home_dir()) {
        let version = [".vscode", ".vscode-insiders", ".cursor", ".windsurf"]
            .iter()
            .flat_map(|dir| {
                fs::read_dir(home.join(dir).join("extensions"))
                    .into_iter()
                    .flatten()
                    .flatten()
            })
            .filter_map(|entry| {
                entry
                    .file_name()
                    .to_str()?
                    .strip_prefix(prefix)
                    .map(|v| v.split('-').next().unwrap().to_owned())
            })
            .max();
        apps.push(ClientApp {
            kind: ClientAppKind::Ide,
            installed: version.is_some(),
            version,
        });
    }
    apps
}
