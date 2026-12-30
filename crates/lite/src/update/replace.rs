use monoize_update::Update;
use std::{fs, path::Path, process::Command};

#[cfg(target_os = "linux")]
pub(super) fn package_owner(exe: &Path) -> Option<(&'static str, String)> {
    for (format, tool, flags) in [
        ("deb", "/usr/bin/dpkg-query", &["-S"][..]),
        ("rpm", "/usr/bin/rpm", &["-qf", "--qf", "%{NAME}"][..]),
    ] {
        let Ok(out) = Command::new(tool).args(flags).arg(exe).output() else {
            continue;
        };
        if out.status.success() {
            let text = String::from_utf8(out.stdout).ok()?;
            let name = text.trim().split(':').next()?;
            if !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+._-".contains(&b))
            {
                return Some((format, name.into()));
            }
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub(super) fn package_owner(_: &Path) -> Option<(&'static str, String)> {
    None
}

pub(super) fn managed(exe: &Path) -> Option<String> {
    let canonical = exe.canonicalize().ok();
    let exe = canonical.as_deref().unwrap_or(exe);
    let has = |part: &str| exe.iter().any(|item| item.eq_ignore_ascii_case(part));
    let manager = std::env::var("MONOIZE_LAUNCHER").unwrap_or_default();
    if has("node_modules") || !manager.is_empty() {
        let command = if manager == "pnpm" || has(".pnpm") || has("pnpm") {
            "pnpm add -g monoize-lite@latest"
        } else if manager == "bun" || has(".bun") || has("bun") {
            "bun install -g monoize-lite@latest"
        } else {
            "npm install -g monoize-lite@latest"
        };
        return Some(format!(
            "Run {command}, then monoize-lite install if this copy starts at login."
        ));
    }
    if let Some((format, package)) = package_owner(exe) {
        let tool = if format == "deb" {
            "apt install --only-upgrade"
        } else {
            "dnf upgrade"
        };
        return Some(format!(
            "Run {tool} {package} or install the newer .{format} package."
        ));
    }
    if exe.with_file_name("monoize-desktop.exe").is_file()
        || has("Monoize.app")
        || exe.with_file_name("monoize-desktop").is_file()
    {
        return Some("Check for updates in Monoize Desktop.".into());
    }
    if has("Cellar") {
        return Some("Run brew upgrade monoize-lite.".into());
    }
    if has("scoop") {
        return Some("Run scoop update monoize-lite.".into());
    }
    if exe.starts_with("/nix/store") {
        return Some("Update your Nix configuration.".into());
    }
    if exe.starts_with("/usr/bin") || exe.starts_with("/bin") {
        return Some("Use your system package manager to update monoize-lite.".into());
    }
    None
}

fn version(exe: &Path, expected: &str, runtime: &tokio::runtime::Runtime) -> Result<(), String> {
    let output = runtime
        .block_on(async {
            let mut command = tokio::process::Command::new(exe);
            command.arg("--version").kill_on_drop(true);
            tokio::time::timeout(std::time::Duration::from_secs(10), command.output()).await
        })
        .map_err(|_| "The executable did not answer within ten seconds.")?
        .map_err(|e| e.to_string())?;
    if output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == expected {
        return Ok(());
    }
    Err(format!(
        "{} did not report version {expected}.",
        exe.display()
    ))
}

fn unpack(work: &Path, archive: &Path) -> Result<std::path::PathBuf, String> {
    let name = archive
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid archive name.")?;
    let root = name
        .strip_suffix(if cfg!(windows) { ".zip" } else { ".tar.gz" })
        .ok_or("Wrong archive format.")?;
    let binary = if cfg!(windows) {
        "monoize-lite.exe"
    } else {
        "monoize-lite"
    };
    let member = format!("{root}/{binary}");
    #[cfg(windows)]
    let tar = std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or("Missing SystemRoot")?)
        .join("System32/tar.exe");
    #[cfg(unix)]
    let tar = "tar";
    let status = Command::new(tar)
        .current_dir(work)
        .arg("-xf")
        .arg(archive)
        .arg(&member)
        .status()
        .map_err(|e| format!("Could not run tar: {e}"))?;
    let staged = work.join(member);
    if !status.success() || !staged.is_file() || staged.is_symlink() {
        return Err("Could not extract monoize-lite.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    Ok(staged)
}

pub(super) fn install(
    exe: &Path,
    runtime: &tokio::runtime::Runtime,
    client: &reqwest::Client,
    update: &Update<'_>,
    work: &Path,
) -> Result<(), String> {
    let archive = work.join(update.filename());
    runtime.block_on(async {
        let mut file = tokio::fs::File::create_new(&archive)
            .await
            .map_err(|e| e.to_string())?;
        update
            .download(client, &mut file, |_, _| {})
            .await
            .map_err(|e| format!("Download failed: {}.", e.code()))
    })?;
    let staged = unpack(work, &archive)?;
    version(&staged, update.version, runtime)?;
    // A concurrently queued updater may have started with an older image.
    version(exe, super::CURRENT, runtime)?;
    let previous = crate::install::current_service(exe)?;
    let backup = work.join("previous");
    // Replace in one rename on both platforms. A separate file, not a hard link to a
    // mapped Windows image, can always be deleted by the guard after success.
    #[cfg(unix)]
    fs::hard_link(exe, &backup)
        .map_err(|e| format!("Cannot preserve the previous executable: {e}"))?;
    #[cfg(windows)]
    {
        let copy = work.join("backup");
        fs::copy(exe, &copy).map_err(|e| e.to_string())?;
        fs::rename(copy, &backup).map_err(|e| e.to_string())?;
    }
    fs::rename(staged, exe).map_err(|e| format!("Cannot replace {}: {e}", exe.display()))?;
    version(exe, update.version, runtime)?;
    if let Some(service) = previous {
        crate::install::restart(&service, update.version)?;
    }
    Ok(())
}
