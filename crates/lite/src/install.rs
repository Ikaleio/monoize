use super::{config::DEFAULT_LISTEN, profiles::write_config, term};
use monoize_control::{
    ClientKind, ClientLaunch, ClientPreview, ClientState, ClientUndo, Health, Service,
};
use std::io::{self, IsTerminal};
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

fn command(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program} {}: {} {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim(),
            String::from_utf8_lossy(&output.stdout).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().into())
}

async fn request<T: serde::de::DeserializeOwned>(
    method: &str,
    url: &str,
    payload: Option<&str>,
) -> io::Result<T> {
    let path = monoize_control::endpoint()?;
    #[cfg(unix)]
    let stream = tokio::net::UnixStream::connect(path).await?;
    #[cfg(windows)]
    let stream = tokio::net::windows::named_pipe::ClientOptions::new().open(path)?;
    let (mut send, connection) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .map_err(io::Error::other)?;
    tokio::spawn(connection);
    let request = hyper::Request::builder()
        .method(method)
        .uri(url)
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(payload.map_or_else(axum::body::Body::empty, |s| {
            axum::body::Body::from(s.to_owned())
        }))
        .unwrap();
    let reply = send.send_request(request).await.map_err(io::Error::other)?;
    let status = reply.status();
    let body = axum::body::to_bytes(axum::body::Body::new(reply.into_body()), 16 * 1024 * 1024)
        .await
        .map_err(io::Error::other)?;
    if !status.is_success() {
        let data: serde_json::Value = serde_json::from_slice(&body)?;
        let message = data["error"]["message"]
            .as_str()
            .unwrap_or("Lite rejected this request.");
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            message.to_owned(),
        ));
    }
    Ok(serde_json::from_slice(&body)?)
}

fn call<T: serde::de::DeserializeOwned>(
    method: &str,
    url: &str,
    timeout: Duration,
    payload: Option<&str>,
) -> io::Result<T> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async { tokio::time::timeout(timeout, request(method, url, payload)).await })
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Lite did not answer in time."))?
}

fn service(timeout: Duration) -> io::Result<Service> {
    call("GET", "/api/dashboard/service", timeout, None)
}

/// Ask the current scheduled task to finish live streams first. Older versions
/// do not implement this request, so their first upgrade uses the normal task stop.
#[cfg(windows)]
pub fn drain() -> Result<bool, String> {
    let end = Instant::now() + Duration::from_secs(31);
    match call::<serde_json::Value>(
        "POST",
        "/api/dashboard/service/drain",
        Duration::from_secs(2),
        None,
    ) {
        Ok(_) => {}
        Err(e) if offline(&e) || e.kind() == io::ErrorKind::InvalidInput => return Ok(false),
        Err(e) => return Err(format!("Could not drain Lite: {e}")),
    }
    while Instant::now() < end {
        if service(Duration::from_millis(500)).is_err_and(|e| offline(&e)) {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(false)
}

pub(super) fn restart(previous: &Service, expected: &str) -> Result<(), String> {
    #[cfg(windows)]
    if let Err(error) = drain() {
        eprintln!("{error}");
    }
    platform::restart()?;
    wait_for(&previous.config_path, expected, previous.serving.is_some())?;
    Ok(())
}

fn query(timeout: Duration) -> Result<Service, String> {
    service(timeout).map_err(|e| format!("Cannot contact Monoize Lite: {e}"))
}

fn offline(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}

fn prepare_fx() -> io::Result<()> {
    let timeout = Duration::from_secs(15);
    let clients: Vec<ClientState> = call("GET", "/api/dashboard/clients", timeout, None)?;
    let fx = clients
        .iter()
        .find(|client| client.client == ClientKind::Fx)
        .expect("fx client state");
    if fx.active.is_some() {
        return Ok(());
    }
    let mut options = serde_json::Map::new();
    if let Some(model) = fx
        .options
        .iter()
        .find(|opt| opt.id == "model" && opt.required)
    {
        if model.choices.is_empty() {
            eprintln!("Enter the exact model ID your Lite upstream accepts (Enter cancels).");
        } else {
            eprintln!(
                "Which model should fx start with? {}",
                model.choices.join(", ")
            );
        }
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        if input.trim().is_empty() {
            return Err(io::Error::other("Cancelled. No settings were changed."));
        }
        options.insert("model".into(), input.trim().into());
    }
    let payload = serde_json::json!({"mode":"beside","options":options}).to_string();
    let url = "/api/dashboard/clients/fx";
    let preview: ClientPreview = call("POST", &format!("{url}/preview"), timeout, Some(&payload))?;
    for file in preview.files {
        eprintln!("{}\n{}", file.path, file.change);
    }
    eprintln!(
        "fx needs an entry to keep using your existing sessions. Add these files and settings without changing the default? [y/N]"
    );
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim(), "y" | "Y" | "yes") {
        return Err(io::Error::other("Cancelled. No settings were changed."));
    }
    let _: ClientState = call(
        "PUT",
        &format!("{url}?revision={}", preview.revision),
        timeout,
        Some(&payload),
    )?;
    Ok(())
}

pub(super) fn launch(client: ClientKind, args: Vec<String>) -> Result<(), String> {
    if client == ClientKind::Kimi
        && std::env::vars_os()
            .any(|(name, _)| name.to_str().is_some_and(|s| s.starts_with("KIMI_MODEL_")))
    {
        return Err(
            "Remove the existing KIMI_MODEL_ overrides before launching Kimi Code through Lite."
                .into(),
        );
    }
    let url = format!("/api/dashboard/clients/{}/launch", client.as_str());
    let spec: ClientLaunch = (|| {
        if client == ClientKind::Fx && io::stdin().is_terminal() {
            prepare_fx()?;
        }
        call("POST", &url, Duration::from_secs(30), None)
    })()
    .map_err(|e| {
        if offline(&e) {
            "Start Monoize Lite before launching a client.".into()
        } else {
            e.to_string()
        }
    })?;
    let mut spec = spec;
    let mut args = args;
    if client == ClientKind::Dsh {
        if args.is_empty() {
            spec.args[0] = "web".into();
        } else if matches!(args[0].as_str(), "web" | "headless") {
            spec.args[0] = args.remove(0);
        }
    }
    let mut command = Command::new(&spec.program);
    for name in spec.unset_env {
        command.env_remove(name);
    }
    let flags = &args[..args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len())];
    let implicit = spec.args.iter().filter(|flag| {
        !matches!(flag.as_str(), "--standalone" | "--no-server") || !flags.contains(flag)
    });
    command.args(implicit).args(args).envs(spec.env);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(format!("{}: {}", spec.program, command.exec()))
    }
    #[cfg(windows)]
    {
        let status = command
            .status()
            .map_err(|e| format!("{}: {e}", spec.program))?;
        std::process::exit(status.code().unwrap_or(1));
    }
}

pub(super) fn undo(client: Option<ClientKind>) -> Result<(), String> {
    let mut url = String::from("/api/dashboard/clients");
    if let Some(kind) = client {
        url.push('/');
        url.push_str(kind.as_str());
    }
    let result: ClientUndo = match call("DELETE", &url, Duration::from_secs(30), None) {
        Ok(result) => result,
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => return Err(error.to_string()),
        Err(error) => {
            #[cfg(unix)]
            let _lock=super::control::Listener::lock(&monoize_control::endpoint().map_err(|e|e.to_string())?).map_err(|e|format!("Cannot contact Lite ({error}) or lock its settings ({e}). Stop the service and run undo again."))?;
            #[cfg(windows)]
            if !offline(&error) && query(Duration::from_secs(1)).is_ok() {
                return Err(error.to_string());
            }
            super::clients::undo(client).map_err(|e| e.message)?
        }
    };
    for id in result.kept_keys {
        eprintln!("Kept edited API key {id}. Remove it in API Keys if no longer needed.");
    }
    if !result.errors.is_empty() {
        return Err(result.errors.join("\n"));
    }
    println!(
        "Client settings restored. Restart running clients; sessions saved with a removed provider may need Monoize or another model."
    );
    Ok(())
}

pub(super) fn current_path() -> Option<std::path::PathBuf> {
    query(Duration::from_secs(1)).ok().map(|v| v.config_path)
}

pub(super) fn current_service(exe: &Path) -> Result<Option<Service>, String> {
    match service(Duration::from_secs(3)) {
        Ok(state) => {
            let matches = state.executable.as_deref().is_some_and(|path| {
                let real = path.canonicalize().ok();
                let path = real.as_deref().unwrap_or(path);
                path == exe
                    || (cfg!(windows) && path.as_os_str().eq_ignore_ascii_case(exe.as_os_str()))
            });
            Ok(matches.then_some(state))
        }
        Err(error) if offline(&error) => Ok(None),
        Err(error) => Err(format!("Cannot contact Monoize Lite: {error}")),
    }
}

#[cfg(unix)]
fn running(config: &Path) -> bool {
    query(Duration::from_secs(1)).is_ok_and(|state| {
        state.config_path == config && state.version == env!("CARGO_PKG_VERSION")
    })
}

fn temporary_executable(exe: &Path) -> bool {
    // npm exec uses _npx even in a custom cache. Bun uses .bunx-<uid> on Unix
    // and bunx-<user>-<package> in the Windows temp directory.
    if exe.ancestors().filter_map(Path::file_name).any(|name| {
        let name = name.to_string_lossy();
        name.eq_ignore_ascii_case("_npx") || name.starts_with(".bunx-") || name.starts_with("bunx-")
    }) {
        return true;
    }
    let temp = std::env::temp_dir();
    let canonical = exe.canonicalize().unwrap_or_else(|_| exe.to_owned());
    if temp.is_absolute() && canonical.starts_with(temp.canonicalize().unwrap_or(temp)) {
        return true;
    }
    #[cfg(unix)]
    for dir in ["/tmp", "/var/tmp", "/private/tmp", "/private/var/tmp"] {
        if canonical.starts_with(dir) {
            return true;
        }
    }
    false
}

pub(super) fn install(config: &Path, standalone: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if temporary_executable(&exe) {
        return Err(
            "Cannot install a service from an npx, bunx or temporary directory; run npm install -g monoize-lite followed by monoize-lite install, or move this executable to a permanent location and retry."
                .into(),
        );
    }
    let _lock = super::lifecycle::lock("install")?;
    if !config.try_exists().map_err(|e| e.to_string())? {
        let starter = format!(
            "# Add an upstream in Monoize Desktop or below.\nlisten = \"{DEFAULT_LISTEN}\"\n"
        );
        write_config(config, &starter, false)?;
    }
    #[cfg(windows)]
    drain()?;
    platform::install(&exe, config, standalone)?;
    let state = wait_for(config, env!("CARGO_PKG_VERSION"), false)?;
    println!(
        "{}",
        term::styled(
            "✓ Lite starts at login",
            term::EMERALD,
            term::stdout_color()
        )
    );
    show(&state)
}

fn wait_for(config: &Path, version: &str, serving: bool) -> Result<Service, String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let result = query(deadline.saturating_duration_since(Instant::now()));
        match result {
            Ok(state)
                if state.config_path == config
                    && state.version == version
                    && !state.draining
                    && (!serving
                        || (state.serving.is_some() && state.health == Health::Running)) =>
            {
                return Ok(state);
            }
            Ok(state) if Instant::now() >= deadline => {
                return Err(format!(
                    "Timed out waiting for Lite {} with {}. Lite {} is still serving {}.",
                    version,
                    config.display(),
                    state.version,
                    state.config_path.display()
                ));
            }
            Err(error) if Instant::now() >= deadline => return Err(error),
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

pub(super) fn uninstall() -> Result<(), String> {
    let _lock = super::lifecycle::lock("uninstall")?;
    let restored = undo(None);
    #[cfg(windows)]
    drain()?;
    if let Err(error) = platform::uninstall() {
        return Err(match restored {
            Ok(()) => error,
            Err(e) => format!("{e}\n{error}"),
        });
    }
    println!(
        "{}",
        term::styled(
            "✓ Lite removed from login. Your configuration was kept.",
            term::EMERALD,
            term::stdout_color()
        )
    );
    restored
}

pub(super) fn status(standalone: bool) -> Result<(), String> {
    let state = query(Duration::from_secs(3))?;
    show(&state)?;
    if io::stdout().is_terminal() {
        super::update::status(&state.config_path, standalone);
    }
    Ok(())
}

pub(super) fn health_message(health: &Health) -> String {
    match health {
        Health::Running => "Running".to_owned(),
        Health::NeedsUpstream => "Add an upstream to start the gateway.".into(),
        Health::MissingVariable { upstream, variable } => {
            format!("{upstream}: set {variable} for the service or enter a key.")
        }
        Health::InvalidConfig { message } | Health::ListenFailed { message } => message.clone(),
    }
}

fn show(state: &Service) -> Result<(), String> {
    let ansi = term::stdout_color();
    let message = if state.draining {
        "Finishing active requests".into()
    } else {
        health_message(&state.health)
    };
    let color = if state.health == Health::Running {
        term::EMERALD
    } else {
        term::AMBER
    };
    println!(
        "{} {}",
        term::styled("Monoize Lite", term::BRAND_CYAN, ansi),
        term::styled(message, color, ansi)
    );
    println!("  Version {}", state.version);
    println!(
        "  {} {}",
        term::styled("Config", term::SLATE, ansi),
        state.config_path.display()
    );
    if let Some(url) = &state.serving {
        println!(
            "  {} {}",
            term::styled("Listening", term::SLATE, ansi),
            term::styled(url, term::CYAN, ansi)
        );
    }
    if state.restart_required {
        println!(
            "  {}",
            term::styled("Restart Lite to apply pending changes.", term::AMBER, ansi)
        );
    }
    Ok(())
}

#[cfg(unix)]
fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    const LABEL: &str = "io.monoize.lite";

    fn plist(home: &Path) -> PathBuf {
        home.join("Library/LaunchAgents")
            .join(format!("{LABEL}.plist"))
    }

    fn xml(path: &Path) -> String {
        path.to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    fn domain() -> Result<String, String> {
        Ok(format!("gui/{}", command("/usr/bin/id", &["-u"])?))
    }

    fn bootout(domain: &str) -> Result<(), String> {
        let target = format!("{domain}/{LABEL}");
        if command("/bin/launchctl", &["print", &target]).is_ok() {
            command("/bin/launchctl", &["bootout", &target])?;
            let deadline = Instant::now() + Duration::from_secs(35);
            while command("/bin/launchctl", &["print", &target]).is_ok() {
                if Instant::now() >= deadline {
                    return Err(format!("Timed out waiting for launchd to unload {target}."));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        Ok(())
    }

    pub(super) fn install(exe: &Path, config: &Path, standalone: bool) -> Result<(), String> {
        let home = std::env::home_dir().ok_or("Set HOME to install Lite.")?;
        let path = plist(&home);
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array>
    <string>{}</string>{}<string>service</string><string>-c</string><string>{}</string>
  </array>
  <key>EnvironmentVariables</key><dict>
    <key>HOME</key><string>{}</string>
  </dict>
  <key>SoftResourceLimits</key><dict><key>NumberOfFiles</key><integer>8192</integer></dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
</dict></plist>
"#,
            xml(exe),
            if standalone {
                ""
            } else {
                "<string>lite</string>"
            },
            xml(config),
            xml(&home)
        );
        let domain = domain()?;
        let target = format!("{domain}/{LABEL}");
        if std::fs::read_to_string(&path).is_ok_and(|s| s == plist)
            && command("/bin/launchctl", &["print", &target]).is_ok()
            && running(config)
        {
            return Ok(());
        }
        write_config(&path, &plist, true)?;
        bootout(&domain)?;
        command(
            "/bin/launchctl",
            &["bootstrap", &domain, &path.to_string_lossy()],
        )?;
        Ok(())
    }

    pub(super) fn restart() -> Result<(), String> {
        let home = std::env::home_dir().ok_or("Set HOME to restart Lite.")?;
        let domain = domain()?;
        bootout(&domain)?;
        command(
            "/bin/launchctl",
            &["bootstrap", &domain, &plist(&home).to_string_lossy()],
        )?;
        Ok(())
    }

    pub(super) fn uninstall() -> Result<(), String> {
        bootout(&domain()?)?;
        remove(&plist(
            &std::env::home_dir().ok_or("Set HOME to uninstall Lite.")?,
        ))
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use super::*;
    const UNIT: &str = "monoize-lite.service";

    fn unit() -> Result<PathBuf, String> {
        Ok(super::super::cli::config_home()
            .ok_or("Set HOME or XDG_CONFIG_HOME.")?
            .join("systemd/user")
            .join(UNIT))
    }

    fn quote(path: &Path) -> String {
        path.to_string_lossy()
            .replace('\\', r"\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
            .replace('\n', "\\n")
    }

    pub(super) fn install(exe: &Path, config: &Path, standalone: bool) -> Result<(), String> {
        let contents = format!(
            r#"[Unit]
Description=Monoize Lite
[Service]
ExecStart=":{}" {}service -c "{}"
LimitNOFILE=8192
Restart=on-failure
RestartSec=2
[Install]
WantedBy=default.target
"#,
            quote(exe),
            if standalone { "" } else { "lite " },
            quote(config)
        );
        let path = unit()?;
        let changed = !std::fs::read_to_string(&path).is_ok_and(|s| s == contents);
        if changed {
            write_config(&path, &contents, true)?;
            command("systemctl", &["--user", "daemon-reload"])?;
        }
        command("systemctl", &["--user", "enable", UNIT])?;
        command(
            "systemctl",
            &[
                "--user",
                if changed || !running(config) {
                    "restart"
                } else {
                    "start"
                },
                UNIT,
            ],
        )?;
        Ok(())
    }

    pub(super) fn restart() -> Result<(), String> {
        // An immediately exiting candidate can exhaust systemd's burst budget before
        // the health deadline. The budget must not block starting the restored image.
        command("systemctl", &["--user", "reset-failed", UNIT])?;
        command("systemctl", &["--user", "restart", UNIT])?;
        Ok(())
    }

    pub(super) fn uninstall() -> Result<(), String> {
        let path = unit()?;
        if path.exists() {
            command("systemctl", &["--user", "disable", "--now", UNIT])?;
            remove(&path)?;
            command("systemctl", &["--user", "daemon-reload"])?;
        }
        Ok(())
    }
}

#[cfg(windows)]
pub(super) fn user_sid() -> io::Result<String> {
    let output =
        command("whoami.exe", &["/user", "/fo", "csv", "/nh"]).map_err(io::Error::other)?;
    let sid = output
        .rsplit(',')
        .next()
        .unwrap_or_default()
        .trim_matches('"');
    if !sid.starts_with("S-1-") || !sid[2..].bytes().all(|b| b == b'-' || b.is_ascii_digit()) {
        return Err(io::Error::other(
            "Cannot identify the current Windows user.",
        ));
    }
    Ok(sid.into())
}

#[cfg(windows)]
mod platform {
    use super::*;

    fn task(script: &str) -> Result<(), String> {
        let shell =
            std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or("Missing SystemRoot.")?)
                .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let script = format!(
            r#"$ErrorActionPreference='Stop'; $sid='{}'; $name='Monoize Lite '+$sid
function Stop-Lite {{
    $task = Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
    if (!$task -or $task.State -ne 'Running') {{ return }}
    # Stop-ScheduledTask ends the PowerShell action, but a non-responsive Lite child can
    # survive. Take handles only to children of this exact action before stopping it.
    $running = Get-CimInstance Win32_Process -Filter "Name='monoize-lite.exe'" | ForEach-Object {{
        if (!$_.ExecutablePath -or $_.CommandLine -notmatch '\sservice\s+-c\s') {{ return }}
        $parent = Get-CimInstance Win32_Process -Filter "ProcessId=$($_.ParentProcessId)"
        if ($parent.ExecutablePath -ne $task.Actions.Execute -or !$parent.CommandLine) {{ return }}
        if (!$parent.CommandLine.EndsWith($task.Actions.Arguments,[StringComparison]::OrdinalIgnoreCase)) {{ return }}
        $process = Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue
        if ($process -and !$process.HasExited) {{ $null = $process.Handle; $process }}
    }}
    Stop-ScheduledTask -TaskName $name
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    while ((Get-ScheduledTask -TaskName $name).State -eq 'Running') {{
        if ([DateTime]::UtcNow -gt $deadline) {{ throw 'Timed out stopping Lite.' }}
        Start-Sleep -Milliseconds 100
    }}
    foreach ($process in $running) {{
        if (!$process.WaitForExit(1000)) {{
            $process.Kill()
            if (!$process.WaitForExit(5000)) {{ throw 'The previous Lite service did not exit.' }}
        }}
    }}
}}
{script}"#,
            user_sid().map_err(|e| e.to_string())?
        );
        command(
            &shell.to_string_lossy(),
            &[
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &script,
            ],
        )?;
        Ok(())
    }

    pub(super) fn install(exe: &Path, config: &Path, standalone: bool) -> Result<(), String> {
        let literal = |path: &Path| path.to_string_lossy().replace('\'', "''");
        // Task Scheduler otherwise opens a persistent console for a login task. Escape
        // literals once for the action's command and again for the registration script.
        let args = format!(
            r#"-NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -Command "& '{}' {}service -c '{}'; exit $LASTEXITCODE""#,
            literal(exe),
            if standalone { "" } else { "lite " },
            literal(config),
        ).replace('\'', "''");
        task(&format!(
            r#"
$shell = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe"
$action = New-ScheduledTaskAction -Execute $shell -Argument '{args}'
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $sid
$principal = New-ScheduledTaskPrincipal -UserId $sid -LogonType Interactive -RunLevel Limited
$settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
Stop-Lite
Register-ScheduledTask -TaskName $name -Action $action -Principal $principal -Trigger $trigger -Settings $settings -Force | Out-Null
Start-ScheduledTask -TaskName $name
"#
        ))
    }

    pub(super) fn restart() -> Result<(), String> {
        task(
            r#"
Stop-Lite
Start-ScheduledTask -TaskName $name
"#,
        )
    }

    pub(super) fn uninstall() -> Result<(), String> {
        task(
            r#"
if (Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue) {
  Stop-Lite
  Unregister-ScheduledTask -TaskName $name -Confirm:$false
}
"#,
        )
    }
}
