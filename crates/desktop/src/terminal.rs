use crate::{
    commands::{self, Failure},
    preferences,
};
use monoize_control::ClientKind;
use std::path::Path;
use std::process::Command;
use tao::window::Window;

fn id(client: ClientKind) -> Result<&'static str, Failure> {
    if client == ClientKind::ClaudeDesktop {
        return Err(Failure::other("This app has no CLI"));
    }
    Ok(client.as_str())
}

pub fn copy(client: ClientKind) -> Result<String, Failure> {
    let client = id(client)?;
    command(&commands::engine_path()?, client)
}

fn command(engine: &Path, client: &str) -> Result<String, Failure> {
    let exe = engine
        .to_str()
        .ok_or_else(|| Failure::other("Invalid Monoize path"))?;
    #[cfg(windows)]
    let executable = format!("& '{}'", exe.replace('\'', "''"));
    #[cfg(unix)]
    let executable = quote(exe);
    Ok(format!("{executable} launch {client}"))
}

#[cfg(unix)]
fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

// Create the native sheet on the event loop. Only its result goes to Tokio.
pub fn choose(
    client: ClientKind,
    window: &Window,
) -> impl Future<Output = Result<(), Failure>> + Send + 'static {
    let selection = id(client).map(|client| {
        let mut dialog = rfd::AsyncFileDialog::new().set_parent(window);
        if let Some(last) = preferences::folder(client) {
            dialog = dialog.set_directory(last);
        }
        (client, dialog.pick_folder())
    });
    async move {
        let (client, selection) = selection?;
        let Some(selection) = selection.await else {
            return Ok(());
        };
        tokio::task::spawn_blocking(move || {
            let dir = selection.path();
            let engine = commands::engine_path()?;
            let line = command(&engine, client)?;
            preferences::remember_folder(client, dir).map_err(Failure::other)?;
            open(dir, &line).map_err(Failure::other)
        })
        .await
        .map_err(Failure::other)?
    }
}

#[cfg(unix)]
fn script(dir: &Path, line: &str) -> anyhow::Result<String> {
    let dir = quote(
        dir.to_str()
            .ok_or_else(|| anyhow::anyhow!("Invalid folder name"))?,
    );
    Ok(format!(
        r#"if cd {dir} && {line}; then exit 0; fi
printf '\nPress Return to close… '
IFS= read -r answer
exit 1
"#
    ))
}

#[cfg(target_os = "macos")]
fn open(dir: &Path, line: &str) -> anyhow::Result<()> {
    use std::{fs::Permissions, io::Write, os::unix::fs::PermissionsExt};
    let mut file = tempfile::Builder::new()
        .prefix("Monoize-")
        .suffix(".command")
        .tempfile()?;
    file.as_file()
        .set_permissions(Permissions::from_mode(0o700))?;
    write!(
        file,
        "#!/bin/sh\n/bin/rm -f -- \"$0\"\n{}",
        script(dir, line)?
    )?;
    let path = file.into_temp_path();
    let result = Command::new("/usr/bin/open").arg(&path).output()?;
    if !result.status.success() {
        let result = Command::new("/usr/bin/open")
            .args(["-a", "Terminal"])
            .arg(&path)
            .output()?;
        anyhow::ensure!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    // Launch Services returns before the terminal reads the file. It removes
    // itself immediately on entry; the guard also covers a cancelled handoff.
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        drop(path);
    });
    Ok(())
}

#[cfg(windows)]
fn open(dir: &Path, line: &str) -> anyhow::Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::os::windows::process::CommandExt;
    let path = dir
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Invalid folder name"))?
        .replace('\'', "''");
    // The encoded command is one argument to wt and PowerShell, even when
    // paths contain semicolons, quotes, spaces or dollars.
    let script = format!(
        "if (Set-Location -LiteralPath '{path}' -PassThru) {{ {line}; if ($?) {{ exit 0 }} }}; Read-Host 'Press Return to close'; exit 1"
    );
    let data = STANDARD.encode(
        script
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    let args = ["-NoLogo", "-EncodedCommand", &data];
    let launch = Command::new("wt.exe")
        .args(["new-tab", "powershell.exe"])
        .args(args)
        .spawn();
    if launch.is_err() {
        Command::new("powershell.exe")
            .creation_flags(0x10)
            .args(args)
            .spawn()?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn open(dir: &Path, line: &str) -> anyhow::Result<()> {
    let script = script(dir, line)?;
    let configured_shell = std::env::var("SHELL").ok();
    let shell = configured_shell
        .as_deref()
        .filter(|shell| {
            matches!(
                Path::new(shell).file_name().and_then(|name| name.to_str()),
                Some("sh" | "bash" | "zsh" | "ksh" | "dash")
            )
        })
        .unwrap_or("/bin/sh");
    let login = format!("exec /bin/sh -c {}", quote(&script));
    let configured = std::env::var("TERMINAL").ok();
    for spec in [
        Some("xdg-terminal-exec"),
        configured.as_deref(),
        Some("x-terminal-emulator"),
        Some("gnome-terminal"),
        Some("konsole"),
        Some("xterm"),
    ]
    .into_iter()
    .flatten()
    {
        let Ok(parts) = shell_words::split(spec) else {
            continue;
        };
        let Some((program, args)) = parts.split_first() else {
            continue;
        };
        let sep = match Path::new(program).file_name().and_then(|n| n.to_str()) {
            Some("gnome-terminal" | "xdg-terminal-exec" | "kgx") => "--",
            _ => "-e",
        };
        let result = Command::new(program)
            .args(args)
            .current_dir(dir)
            .args([sep, shell, "-ilc", &login])
            .spawn();
        match result {
            Ok(mut child) => {
                std::thread::Builder::new().spawn(move || {
                    _ = child.wait();
                })?;
                return Ok(());
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err.into()),
        }
    }
    anyhow::bail!("No terminal found. Set TERMINAL to your terminal command.")
}
