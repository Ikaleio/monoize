use crate::edit::{Error, invalid};
use monoize_control::{ClientApp, ClientAppKind, ClientMode};

pub(super) enum AppTarget {
    Bundle {
        kind: ClientAppKind,
        label: &'static str,
        names: &'static [&'static str],
        id: &'static str,
        deb: Option<&'static str>,
        appx: Option<&'static str>,
        launch: bool,
    },
    VsCode(&'static str),
    JetBrains,
}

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
    if let Some(path) = output(
        env::var_os("SHELL")
            .filter(|p| {
                let shell = Path::new(p);
                shell.is_absolute()
                    && matches!(
                        shell.file_name().and_then(|s| s.to_str()),
                        Some("sh" | "bash" | "zsh" | "ksh" | "dash")
                    )
            })
            .unwrap_or_else(|| "/bin/sh".into()),
        &["-lc", "printf '\\n%s' \"$PATH\""],
    ) && let Some(last) = path.lines().last()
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
                ".kimi-code/bin",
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

pub(super) fn output(program: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> Option<String> {
    let (ok, text) = capture(program, args)?;
    ok.then_some(text)
}

fn capture(program: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> Option<(bool, String)> {
    use std::io::Read;
    let mut command = Command::new(program);
    let home;
    let catalog = args == ["debug", "models", "--bundled"];
    if catalog || args == ["--version"] {
        home = tempfile::tempdir().ok()?;
        // Keep HOME for version managers like mise. Redirect client data, not the shim.
        for var in [
            "CODEX_HOME",
            "CLAUDE_CONFIG_DIR",
            "ZCODE_DATA_BASE_DIR",
            "DSH_HOME",
            "FX_HOME",
            "OPENCODE_CONFIG_DIR",
            "PI_CODING_AGENT_DIR",
            "PI_CONFIG_DIR",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
        ] {
            command.env(var, home.path());
        }
        #[cfg(windows)]
        command
            .env("APPDATA", home.path())
            .env("LOCALAPPDATA", home.path());
        command.current_dir(home.path());
    }
    let limit = if catalog {
        16 * 1024 * 1024
    } else {
        1024 * 1024
    };
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let done = stdout.take(limit + 1).read_to_end(&mut bytes);
        let _ = tx.send(done.map(|_| bytes));
    });
    let end = Instant::now() + Duration::from_secs(3);
    let bytes = rx
        .recv_timeout(end.saturating_duration_since(Instant::now()))
        .ok()
        .and_then(Result::ok)
        .filter(|b| b.len() <= limit as usize);
    while bytes.is_some() && Instant::now() < end {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Some((
                    status.success(),
                    String::from_utf8_lossy(bytes.as_ref()?).trim().to_owned(),
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

pub(super) fn program(bin: &str) -> Option<PathBuf> {
    let path = candidate(bin)?;
    (bin != "dsh" || version(&path, false).is_some()).then_some(path)
}

pub(super) fn candidate(bin: &str) -> Option<PathBuf> {
    static PATHS: LazyLock<Vec<PathBuf>> = LazyLock::new(paths);
    let configured = match bin {
        "kimi" => env::var_os("KIMI_INSTALL_DIR").map(|p| PathBuf::from(p).join("bin")),
        "zcode" => env::var_os("ZCODE_DIST_BIN_DIR").map(PathBuf::from),
        _ => None,
    };
    configured
        .iter()
        .filter(|p| p.is_absolute())
        .chain(PATHS.iter())
        .find_map(|dir| {
            let path = dir.join(bin);
            // The desktop packages may put a GUI executable under the CLI name.
            if matches!(bin, "opencode" | "zcode")
                && let Ok(real) = path.canonicalize()
                && (real.starts_with("/opt/ZCode") && real.ends_with("zcode")
                    || real.starts_with("/opt/OpenCode")
                    || real.ends_with("OpenCode.app/Contents/MacOS/OpenCode")
                    || real.ends_with("ZCode.app/Contents/MacOS/ZCode")
                    || real == Path::new("/usr/bin/opencode")
                        && Path::new("/usr/share/opencode/opencode-cli").is_file())
            {
                let cli = PathBuf::from("/usr/share/opencode/opencode-cli");
                return (bin == "opencode" && cli.is_file()).then_some(cli);
            }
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

fn cached(
    path: &Path,
    stamp: Option<SystemTime>,
    probe: bool,
    compute: impl FnOnce() -> Option<String>,
) -> Option<String> {
    if let Some((old, value)) = VERSIONS.lock().unwrap().get(path)
        && *old == stamp
    {
        return value.clone();
    }
    if !probe {
        return None;
    }
    let value = compute();
    VERSIONS
        .lock()
        .unwrap()
        .insert(path.to_owned(), (stamp, value.clone()));
    value
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().ok()?.modified().ok()
}

pub(super) fn version(path: &Path, probe: bool) -> Option<String> {
    let bin = path.file_stem()?.to_str()?;
    let pkg = match bin {
        "kimi" => return npm_version(path, "@moonshot-ai/kimi-code"), // --version removes an installer backup.
        "dsh" => Some("@deepseek-ai/dsh"),
        "claude" => Some("@anthropic-ai/claude-code"),
        "codex" => Some("@openai/codex"),
        "opencode" => Some("@opencode/cli"),
        "pi" => Some("@earendil-works/pi-coding-agent"),
        "omp" => Some("@oh-my-pi/pi-coding-agent"),
        _ => None,
    };
    if let Some(version) = pkg.and_then(|name| npm_version(path, name)) {
        return Some(version);
    }
    cached(path, modified(path), probe, || {
        if bin == "codex"
            && let Some(value) = super::codex::cached_version(path)
        {
            return Some(value);
        }
        let text = output(path, &["--version"])?;
        if bin == "dsh" && !text.to_ascii_lowercase().contains("deepseek harness") {
            return None;
        }
        text.split(|c: char| !c.is_ascii_digit() && c != '.')
            .find(|s| s.matches('.').count() == 2 && s.split('.').all(|part| !part.is_empty()))
            .map(str::to_owned)
    })
}

pub(super) fn require(bin: &str) -> Result<PathBuf, Error> {
    let path = candidate(bin).ok_or_else(|| {
        invalid(format!(
            "Install the {bin} command or add it to your login PATH."
        ))
    })?;
    let release = version(&path, true);
    if bin == "dsh" && release.is_none() {
        return Err(invalid("Install DeepSeek Harness to use dsh."));
    }
    if bin == "opencode" && !release.is_some_and(|v| v.starts_with("2.")) {
        return Err(invalid("Install OpenCode v2 before connecting it."));
    }
    Ok(path)
}

pub(super) fn signed_in(program: &Path, args: &[&str]) -> Result<bool, Error> {
    capture(program, args).map(|(ok, _)| ok).ok_or_else(|| {
        invalid(format!(
            "Could not check the sign-in with {}. Check the installation and try again.",
            program.display()
        ))
    })
}

#[cfg(target_os = "macos")]
fn bundle(target: &AppTarget) -> Option<(PathBuf, String)> {
    let AppTarget::Bundle { names, id, .. } = *target else {
        return None;
    };
    for root in [
        env::home_dir()?.join("Applications"),
        PathBuf::from("/Applications"),
    ] {
        for app in names {
            let path = root.join(format!("{app}.app"));
            let plist = path.join("Contents/Info.plist");
            if !plist.is_file() {
                continue;
            }
            let field = |key: &str| {
                output(
                    "/usr/bin/plutil",
                    &["-extract", key, "raw", "-o", "-", plist.to_str()?],
                )
            };
            let version = cached(&plist, modified(&plist), true, || {
                (field("CFBundleIdentifier").as_deref() == Some(id))
                    .then(|| field("CFBundleShortVersionString"))
                    .flatten()
            });
            if let Some(version) = version {
                return Some((path, version));
            }
        }
    }
    None
}

fn app_version(target: &AppTarget) -> Option<String> {
    let AppTarget::Bundle {
        names,
        id,
        deb,
        appx,
        ..
    } = *target
    else {
        return None;
    };
    #[cfg(target_os = "macos")]
    {
        let _ = (names, id, deb, appx);
        bundle(target).map(|(_, v)| v)
    }
    #[cfg(windows)]
    {
        let _ = (deb, id);
        if let Some(pkg) = appx {
            return cached(Path::new(pkg), None, true, || {
                output(
                    "powershell.exe",
                    &[
                        "-NoProfile",
                        "-NonInteractive",
                        "-Command",
                        &format!("(Get-AppxPackage -Name {pkg}).Version"),
                    ],
                )
                .filter(|s| !s.is_empty())
            });
        }
        let path = PathBuf::from(env::var_os("LOCALAPPDATA")?)
            .join(format!("Programs/{}/resources/app/package.json", names[0]));
        manifest(&path).map(|pkg| pkg.version)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = (names, id, appx);
        let db = Path::new("/var/lib/dpkg/status");
        let bin = deb?;
        cached(&db.join(bin), modified(db), true, || {
            let info = output(
                "/usr/bin/dpkg-query",
                &["-W", "-f=${db:Status-Status}:${Version}", bin],
            )?;
            info.strip_prefix("installed:").map(str::to_owned)
        })
    }
}

#[derive(serde::Deserialize)]
struct Package {
    publisher: Option<String>,
    name: String,
    version: String,
}

fn manifest(path: &Path) -> Option<Package> {
    serde_json::from_reader(fs::File::open(path).ok()?).ok()
}

fn npm_version(path: &Path, name: &str) -> Option<String> {
    let resolved = path.canonicalize().ok()?;
    let parent = resolved.parent()?;
    [
        parent.join("package.json"),
        parent.join("../package.json"),
        parent.join("node_modules").join(name).join("package.json"),
    ]
    .iter()
    .filter_map(|p| manifest(p))
    .find(|pkg| pkg.name == name)
    .map(|pkg| pkg.version)
}

fn vscode(prefix: &str) -> Option<(PathBuf, String)> {
    let home = env::home_dir()?;
    let id = prefix.trim_end_matches('-');
    let (publisher, name) = id.split_once('.')?;
    [".vscode", ".vscode-insiders", ".cursor", ".windsurf"]
        .into_iter()
        .flat_map(|dir| {
            fs::read_dir(home.join(dir).join("extensions"))
                .into_iter()
                .flatten()
                .flatten()
        })
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|s| s.starts_with(prefix))
        })
        .filter_map(|entry| {
            let pkg = manifest(&entry.path().join("package.json"))?;
            (pkg.publisher.as_deref() == Some(publisher) && pkg.name == name)
                .then_some((entry.path(), pkg.version))
        })
        .max_by_key(|(_, s)| version_parts(s))
}

pub(super) fn companion(client: &super::Client) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    if client.kind == super::ClientKind::Codex
        && let Some((path, _)) = client.apps.iter().find_map(bundle)
    {
        let resources = path.join("Contents/Resources");
        if let Some(path) = ["codex-cli/CodexCLI.app/Contents/MacOS/codex", "codex"]
            .into_iter()
            .map(|p| resources.join(p))
            .find(|p| p.is_file())
        {
            return Some(path);
        }
    }
    let (root, _) = client.apps.iter().find_map(|target| {
        if let AppTarget::VsCode(prefix) = target {
            vscode(prefix)
        } else {
            None
        }
    })?;
    let name = format!("{}{}", client.bin, env::consts::EXE_SUFFIX);
    if client.kind == super::ClientKind::ClaudeCode {
        let path = root.join("resources/native-binary").join(name);
        return path.is_file().then_some(path);
    }
    let os = match env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        os => os,
    };
    let arch = match env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        arch => arch,
    };
    let path = root.join("bin").join(format!("{os}-{arch}")).join(name);
    path.is_file().then_some(path)
}

fn version_parts(value: &str) -> [u64; 3] {
    let mut items = value.split(['.', '-']);
    std::array::from_fn(|_| {
        items
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or_default()
    })
}

fn jetbrains() -> Option<String> {
    #[cfg(target_os = "macos")]
    let root = env::home_dir()?.join("Library/Application Support/JetBrains");
    #[cfg(all(unix, not(target_os = "macos")))]
    let root = super::files::directory("XDG_DATA_HOME", ".local/share")
        .ok()?
        .join("JetBrains");
    #[cfg(windows)]
    let root = PathBuf::from(env::var_os("APPDATA")?).join("JetBrains");
    fs::read_dir(root)
        .ok()?
        .flatten()
        .flat_map(|ide| {
            let base = ide.path();
            [base.join("plugins"), base].into_iter().flat_map(|dir| {
                fs::read_dir(dir.join("claude-code-jetbrains-plugin/lib"))
                    .into_iter()
                    .flatten()
                    .flatten()
            })
        })
        .filter_map(|entry| {
            let file = entry.file_name();
            let version = file
                .to_str()?
                .strip_prefix("claude-code-jetbrains-plugin-")?
                .strip_suffix(".jar")?;
            if version.ends_with("-searchableOptions") {
                return None;
            }
            let path = entry.path();
            cached(&path, modified(&path), true, || {
                #[cfg(unix)]
                let xml = output(
                    "/usr/bin/unzip",
                    &["-p", path.to_str()?, "META-INF/plugin.xml"],
                )?;
                #[cfg(windows)]
                let xml = output("tar.exe", &["-xOf", path.to_str()?, "META-INF/plugin.xml"])?;
                if !xml.contains("<id>com.anthropic.code.plugin</id>") {
                    return None;
                }
                let version = xml.split_once("<version>")?.1.split_once("</version>")?.0;
                Some(version.to_owned())
            })
        })
        .max_by_key(|s| version_parts(s))
}

pub(super) fn application(client: &super::Client, kind: ClientAppKind) -> Result<PathBuf, Error> {
    for target in client.apps {
        if let AppTarget::Bundle {
            kind: k,
            launch: true,
            label,
            ..
        } = target
            && *k == kind
        {
            #[cfg(target_os = "macos")]
            if let Some((path, _)) = bundle(target) {
                return Ok(path);
            }
            return Err(invalid(format!(
                "Launch requires an installed {label} application on macOS."
            )));
        }
    }
    Err(invalid("This client does not support direct app launch."))
}

pub(super) fn apps(client: &super::Client) -> Vec<ClientApp> {
    let mut apps = Vec::with_capacity(client.apps.len() + 1);
    if !client.modes.contains(&ClientMode::Export) {
        let path = program(client.bin);
        apps.push(ClientApp {
            kind: ClientAppKind::Cli,
            name: client.bin.into(),
            launchable: path.is_some(),
            installed: path.is_some(),
            version: path.and_then(|p| version(&p, false)),
        });
    }
    for target in client.apps {
        let (kind, name, version, launchable) = match *target {
            AppTarget::Bundle {
                kind,
                label,
                launch,
                ..
            } => (
                kind,
                label,
                app_version(target),
                launch && cfg!(target_os = "macos"),
            ),
            AppTarget::VsCode(prefix) => (
                ClientAppKind::Ide,
                "VS Code",
                vscode(prefix).map(|(_, v)| v),
                false,
            ),
            AppTarget::JetBrains => (ClientAppKind::Ide, "JetBrains", jetbrains(), false),
        };
        apps.push(ClientApp {
            kind,
            name: name.into(),
            installed: version.is_some(),
            launchable: launchable && version.is_some(),
            version,
        });
    }
    apps
}
