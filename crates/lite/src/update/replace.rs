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

fn version(exe: &Path, expected: &str) -> Result<(), String> {
    let output = Command::new(exe)
        .arg("--version")
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == expected {
        return Ok(());
    }
    Err(format!(
        "{} did not report version {expected}.",
        exe.display()
    ))
}

fn activate(exe: &Path, expected: &str, config: Option<&Path>) -> Result<(), String> {
    version(exe, expected)?;
    if let Some(config) = config {
        let result = Command::new(exe)
            .arg("install")
            .arg("-c")
            .arg(config)
            .status()
            .map_err(|e| e.to_string())?;
        if !result.success() {
            return Err("The new login service did not answer.".into());
        }
    }
    Ok(())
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
    Ok(staged)
}

fn exchange(exe: &Path, staged: &Path, backup: &Path) -> Result<(), String> {
    #[cfg(unix)]
    fs::hard_link(exe, backup).map_err(|e| format!("Cannot keep the previous executable: {e}"))?;
    #[cfg(windows)]
    fs::rename(exe, backup).map_err(|e| format!("Cannot keep the previous executable: {e}"))?;
    if let Err(e) = fs::rename(staged, exe) {
        return Err(format!("Cannot install the new executable: {e}"));
    }
    Ok(())
}

pub(super) fn install(
    exe: &Path,
    runtime: &tokio::runtime::Runtime,
    client: &reqwest::Client,
    update: &Update<'_>,
) -> Result<(), String> {
    let parent = exe.parent().ok_or("Cannot locate the installation.")?;
    let work = tempfile::Builder::new()
        .prefix(".monoize-update-")
        .tempdir_in(parent)
        .map_err(|e| format!("Cannot stage the update beside {}: {e}", exe.display()))?;
    let archive = work.path().join(update.filename());
    runtime.block_on(async {
        let mut file = tokio::fs::File::create_new(&archive)
            .await
            .map_err(|e| e.to_string())?;
        update
            .download(client, &mut file, |_, _| {})
            .await
            .map_err(|e| format!("Download failed: {}.", e.code()))
    })?;
    let staged = unpack(work.path(), &archive)?;
    version(&staged, update.version)?;
    let config = crate::install::service_config(exe)?;
    let backup = work.path().join("previous");
    if let Err(error) = exchange(exe, &staged, &backup) {
        #[cfg(windows)]
        if backup.exists()
            && let Err(rollback) = fs::rename(&backup, exe)
        {
            let dir = work.keep();
            return Err(format!(
                "{error} Restore {} manually: {rollback}",
                dir.join("previous").display()
            ));
        }
        return Err(error);
    }
    if let Err(error) = activate(exe, update.version, config.as_deref()) {
        if let Err(e) = fs::rename(&backup, exe) {
            let dir = work.keep();
            return Err(format!(
                "{error} Restore {} manually: {e}",
                dir.join("previous").display()
            ));
        }
        activate(exe, super::CURRENT, config.as_deref())?;
        return Err(format!("{error} Restored Monoize Lite {}.", super::CURRENT));
    }
    #[cfg(windows)]
    remove_after_exit(work);
    Ok(())
}

// The old image is still mapped by this very process. Windows can rename it,
// but the staging directory cannot be removed until we exit.
#[cfg(windows)]
fn remove_after_exit(work: tempfile::TempDir) {
    use std::os::windows::process::CommandExt;
    let dir = work.keep();
    let cleanup = Command::new("powershell.exe")
        .creation_flags(0x08000000)
        .env("MONOIZE_STAGE", &dir)
        .env("MONOIZE_UPDATER_PID", std::process::id().to_string())
        .args(["-NoProfile", "-NonInteractive", "-Command",
            "Wait-Process -Id $env:MONOIZE_UPDATER_PID -ErrorAction SilentlyContinue; Remove-Item -LiteralPath $env:MONOIZE_STAGE -Force -Recurse"])
        .spawn();
    if cleanup.is_err() {
        eprintln!(
            "Remove the previous version from {} after this process exits.",
            dir.display()
        );
    }
}
