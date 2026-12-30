use anyhow::{Context, Result, ensure};
use rustix::fs::{Access, CWD, RenameFlags, access, renameat_with};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

pub(super) fn destination() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let app = executable.ancestors().nth(3)?;
    if !executable.ends_with("Contents/MacOS/Monoize")
        || app.extension()? != "app"
        || app.starts_with("/Volumes")
        || app
            .components()
            .any(|p| p.as_os_str() == "AppTranslocation")
        || access(app.parent()?, Access::WRITE_OK).is_err()
    {
        return None;
    }
    Some(app.to_owned())
}

fn run(command: &mut Command) -> Result<()> {
    ensure!(command.output()?.status.success(), "Update command failed");
    Ok(())
}

pub(super) fn replace(image: &Path, version: &str) -> Result<()> {
    let app = destination().context("Cannot replace this app")?;
    let stage = tempfile::Builder::new()
        .prefix(".monoize-")
        .tempdir_in(app.parent().unwrap())?;
    let next = stage.path().join("Monoize.app");
    let mount = tempfile::tempdir()?;
    run(Command::new("/usr/bin/hdiutil")
        .args(["attach", "-readonly", "-nobrowse", "-mountpoint"])
        .arg(mount.path())
        .arg(image))?;
    let copy = run(Command::new("/usr/bin/ditto")
        .arg(mount.path().join("Monoize.app"))
        .arg(&next));
    run(Command::new("/usr/bin/hdiutil")
        .arg("detach")
        .arg(mount.path()))?;
    copy?;
    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&next))?;
    let engine = next.join("Contents/MacOS/monoize-lite");
    let output = Command::new(engine).arg("--version").output()?;
    ensure!(
        output.status.success() && std::str::from_utf8(&output.stdout)?.trim() == version,
        "Wrong bundled version"
    );
    ensure!(next.join("Contents/MacOS/Monoize").is_file(), "Missing app");
    // Keep a complete launchable bundle at the original path even if killed mid-update.
    renameat_with(CWD, &app, CWD, &next, RenameFlags::EXCHANGE)?;
    Ok(())
}
