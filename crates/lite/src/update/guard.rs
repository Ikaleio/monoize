//! A separate process owns the lock and backup. EOF on the parent's pipe means rollback,
//! even if the updating CLI was killed after publishing the file or stopping the service.
use crate::install;
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

pub(super) struct Guard {
    child: Child,
    pub work: PathBuf,
}

impl Guard {
    pub(super) fn start(exe: &Path) -> Result<Self, String> {
        let mut cmd = Command::new(exe);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000200)
                .env("MONOIZE_UPDATE_PID", std::process::id().to_string());
        }
        let mut child = cmd
            .args(["update", "--guard"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut line = String::new();
        if BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .is_err()
            || line.is_empty()
        {
            let _ = child.wait();
            return Err("Cannot prepare a protected update.".into());
        }
        let work = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        Ok(Self { child, work })
    }

    pub(super) fn complete(mut self, success: bool) -> Result<(), String> {
        if success {
            self.child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(b"ok")
                .map_err(|e| e.to_string())?;
        }
        if !self.child.wait().map_err(|e| e.to_string())?.success() {
            return Err(
                "The update guard failed. Check the previous executable before retrying.".into(),
            );
        }
        Ok(())
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // wait() closes the input pipe first, so the guard also cleans up on an ordinary error.
        let _ = self.child.wait();
    }
}

pub(super) fn watch(exe: &Path) -> Result<(), String> {
    let _lock = crate::lifecycle::lock("update")?;
    let dir = exe.parent().ok_or("Cannot locate the installation.")?;
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(".monoize-update-"))
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
            && !entry.path().join("manual-recovery").exists()
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    let work = tempfile::Builder::new()
        .prefix(".monoize-update-")
        .tempdir_in(dir)
        .map_err(|e| format!("Cannot stage the update beside {}: {e}", exe.display()))?;
    let service = install::current_service(exe)?;
    let prior = work.path().join("previous");
    let report = serde_json::to_string(work.path()).map_err(|e| e.to_string())?;
    writeln!(io::stdout(), "{report}")
        .and_then(|_| io::stdout().flush())
        .map_err(|e| e.to_string())?;
    let mut ack = [0; 2];
    if io::stdin().read_exact(&mut ack).is_ok() && &ack == b"ok" {
        #[cfg(windows)]
        cleanup_mapped_image(work);
        return Ok(());
    }
    if !prior.exists() || work.path().join("candidate").exists() {
        return Ok(());
    }
    #[cfg(windows)]
    fs::hard_link(exe, work.path().join("failed")).map_err(|e| e.to_string())?;
    if let Err(error) = fs::rename(&prior, exe) {
        // A failed rollback is not disposable scratch space; keep the sole backup
        // separate from stale staging directories swept by the next invocation.
        let dir = work.keep();
        let _ = fs::write(dir.join("manual-recovery"), b"previous");
        return Err(format!(
            "Restore {} manually: {error}",
            dir.join("previous").display()
        ));
    }
    if let Some(service) = service {
        install::restart(&service, super::CURRENT)?;
    }
    eprintln!("Restored Monoize Lite {}.", super::CURRENT);
    Ok(())
}

// NTFS cannot delete the last link to this running image until both processes exit.
// The next update also sweeps the staging directory if cleanup was interrupted.
#[cfg(windows)]
fn cleanup_mapped_image(work: tempfile::TempDir) {
    use std::os::windows::process::CommandExt;
    let Some(root) = std::env::var_os("SystemRoot") else {
        return;
    };
    let shell = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let _ = Command::new(shell)
        .creation_flags(0x08000000)
        .env("MONOIZE_GUARD_PID",std::process::id().to_string())
        .env("MONOIZE_UPDATE_STAGE",work.keep())
        .args(["-NoProfile","-NonInteractive","-Command",r#"
Wait-Process -Id $env:MONOIZE_UPDATE_PID,$env:MONOIZE_GUARD_PID -Timeout 30 -ErrorAction SilentlyContinue
for ($i=0; $i -lt 20; $i++) {
    Remove-Item -LiteralPath $env:MONOIZE_UPDATE_STAGE -Force -Recurse -ErrorAction SilentlyContinue
    if (!(Test-Path -LiteralPath $env:MONOIZE_UPDATE_STAGE)) { break }
    Start-Sleep -Milliseconds 200
}
"#])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}
