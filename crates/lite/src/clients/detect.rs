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

pub(super) fn version(path: &Path, probe: bool) -> Option<String> {
    // Even --version can remove an installer's backup in Kimi Code 2.11.
    if path.file_stem().is_some_and(|s| s == "kimi") {
        return npm_version(path, "@moonshot-ai/kimi-code");
    }
    if path.file_stem().is_some_and(|s| s == "dsh")
        && let Some(v) = npm_version(path, "@deepseek-ai/dsh")
    {
        return Some(v);
    }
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

#[cfg(target_os = "macos")]
fn bundle(name: &str) -> Option<(PathBuf, String)> {
    let (names, id): (&[&str], &str) = match name {
        "Codex" => (&["ChatGPT", "Codex"], "com.openai.codex"),
        "Claude" => (&["Claude"], "com.anthropic.claudefordesktop"),
        "Antigravity" => (&["Antigravity"], "com.google.antigravity"),
        "Antigravity IDE" => (&["Antigravity IDE"], "com.google.antigravity-ide"),
        "Kimi Code" => (&["Kimi Code"], "com.kimi.code.desktop"),
        "ZCode" => (&["ZCode"], "dev.zcode.app"),
        "DeepSeek Harness" => (&["DeepSeek Harness"], "com.deepseek.dsh"),
        "OpenCode" => (&["OpenCode"], "ai.opencode.desktop"),
        _ => return None,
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
            if field("CFBundleIdentifier").as_deref() == Some(id)
                && let Some(version) = field("CFBundleShortVersionString")
            {
                return Some((path, version));
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn app_version(name: &str) -> Option<String> {
    bundle(name).map(|(_, version)| version)
}

#[cfg(windows)]
fn app_version(name: &str) -> Option<String> {
    let query = match name {
        "Codex" => "(Get-AppxPackage -Name OpenAI.Codex).Version",
        "Claude" => "(Get-AppxPackage -Name Claude).Version",
        _ => {
            let path = PathBuf::from(env::var_os("LOCALAPPDATA")?)
                .join(format!("Programs/{name}/resources/app/package.json"));
            return manifest(&path).map(|pkg| pkg.version);
        }
    };
    output(
        "powershell.exe",
        &["-NoProfile", "-NonInteractive", "-Command", query],
    )
    .filter(|s| !s.is_empty())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn app_version(name: &str) -> Option<String> {
    let bin = match name {
        "Claude" => "claude-desktop",
        "Antigravity" => "antigravity-app",
        "Antigravity IDE" => "antigravity-ide",
        "OpenCode" => "opencode-desktop",
        "Kimi Code" => "kimi-code",
        "ZCode" => "zcode",
        "DeepSeek Harness" => "deepseek-harness",
        _ => return None,
    };
    let info = output(
        "/usr/bin/dpkg-query",
        &["-W", "-f=${db:Status-Status}:${Version}", bin],
    )?;
    info.strip_prefix("installed:").map(String::from)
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
        parent.join("../package.json"),
        parent.join("node_modules").join(name).join("package.json"),
    ]
    .iter()
    .filter_map(|p| manifest(p))
    .find(|pkg| pkg.name == name)
    .map(|pkg| pkg.version)
}

fn vscode(prefix: &str) -> Option<String> {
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
        .filter_map(|entry| manifest(&entry.path().join("package.json")))
        .filter(|pkg| pkg.publisher.as_deref() == Some(publisher) && pkg.name == name)
        .map(|pkg| pkg.version)
        .max_by_key(|s| version_parts(s))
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
        .max_by_key(|s| version_parts(s))
}

pub(super) fn application(
    client: super::ClientKind,
    kind: monoize_control::ClientAppKind,
) -> Result<PathBuf, Error> {
    use monoize_control::ClientAppKind;
    let name = match (client, kind) {
        (super::ClientKind::Agy, ClientAppKind::Desktop) => "Antigravity",
        (super::ClientKind::Kimi, ClientAppKind::Desktop) => "Kimi Code",
        (super::ClientKind::Agy, ClientAppKind::Ide) => "Antigravity IDE",
        _ => return Err(invalid("This client does not support direct app launch.")),
    };
    #[cfg(target_os = "macos")]
    if let Some((path, _)) = bundle(name) {
        return Ok(path);
    }
    Err(invalid(format!(
        "Launch requires an installed {name} application on macOS."
    )))
}

pub(super) fn apps(client: &super::Client) -> Vec<monoize_control::ClientApp> {
    use monoize_control::{ClientApp, ClientAppKind, ClientMode};
    let mut apps = Vec::new();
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
    let agy = client.kind == super::ClientKind::Agy;
    let mut add = |kind, name: &str, version: Option<String>, can_launch: bool| {
        apps.push(ClientApp {
            kind,
            name: name.into(),
            installed: version.is_some(),
            launchable: can_launch && version.is_some(),
            version,
        });
    };
    let gui = (agy || client.kind == super::ClientKind::Kimi) && cfg!(target_os = "macos");
    if let Some(name) = client.desktop {
        let label = match name {
            "Codex" => "ChatGPT (Codex)",
            "Claude" => "Claude Desktop",
            _ => name,
        };
        add(ClientAppKind::Desktop, label, app_version(name), gui);
    }
    if agy {
        add(
            ClientAppKind::Ide,
            "Antigravity IDE",
            app_version("Antigravity IDE"),
            gui,
        );
    }
    if let Some(prefix) = client.ide {
        add(ClientAppKind::Ide, "VS Code", vscode(prefix), false);
    }
    if client.kind == super::ClientKind::ClaudeCode {
        add(ClientAppKind::Ide, "JetBrains", jetbrains(), false);
    }
    apps
}
