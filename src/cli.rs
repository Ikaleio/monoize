use monoize_lite::{LiteRunArgs, term};
use std::path::Path;
pub enum RootCliOutcome {
    Exit,
    Serve { bare: bool },
    Lite(LiteRunArgs),
}

fn is_noninteractive_or_supervised_env() -> bool {
    use std::io::{self, IsTerminal};

    let env_set = |key: &str| std::env::var_os(key).is_some_and(|v| !v.is_empty());
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() || std::process::id() == 1 {
        return true;
    }
    if [
        "PM2_HOME",
        "pm_id",
        "NODE_APP_INSTANCE",
        "INVOCATION_ID",
        "JOURNAL_STREAM",
        "NOTIFY_SOCKET",
        "SUPERVISOR_ENABLED",
        "KUBERNETES_SERVICE_HOST",
        "container",
        "MONOIZE_LISTEN",
        "MONOIZE_DATABASE_DSN",
        "MONOIZE_NODE_ROLE",
        "MONOIZE_PRIMARY_INTERNAL_URL",
        "MONOIZE_REPLICA_TOKEN",
        "MONOIZE_REQUEST_LOG_SPOOL_DIR",
    ]
    .into_iter()
    .any(env_set)
    {
        return true;
    }
    Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists()
}

/// Parses root `monoize` CLI arguments across `serve`, `lite`, `--help`, `--version`,
/// and non-interactive supervisor legacy bare startup.
pub fn dispatch_root_cli() -> Result<RootCliOutcome, String> {
    use term::{render_root_help, render_serve_help, stdout_color};

    let mut args = std::env::args_os().skip(1);
    let Some(first_os) = args.next() else {
        if is_noninteractive_or_supervised_env() {
            return Ok(RootCliOutcome::Serve { bare: true });
        }
        println!("{}", render_root_help(stdout_color()));
        return Ok(RootCliOutcome::Exit);
    };
    let first = first_os
        .to_str()
        .ok_or_else(|| String::from("CLI arguments must be valid UTF-8"))?;
    match first {
        "--version" | "-V" => {
            println!("monoize {}", env!("CARGO_PKG_VERSION"));
            Ok(RootCliOutcome::Exit)
        }
        "--help" | "-h" | "help" => {
            println!("{}", render_root_help(stdout_color()));
            Ok(RootCliOutcome::Exit)
        }
        "serve" => match args.next() {
            None => Ok(RootCliOutcome::Serve { bare: false }),
            Some(flag)
                if matches!(flag.to_str(), Some("--help" | "-h")) && args.next().is_none() =>
            {
                println!("{}", render_serve_help(stdout_color()));
                Ok(RootCliOutcome::Exit)
            }
            Some(other) => Err(format!(
                "unexpected argument '{}' for 'monoize serve' (run 'monoize serve --help')",
                other.to_string_lossy()
            )),
        },
        "lite" => {
            let mut raw_args = Vec::new();
            for arg in args {
                let text = arg
                    .into_string()
                    .map_err(|_| String::from("CLI arguments must be valid UTF-8"))?;
                raw_args.push(text);
            }
            Ok(match monoize_lite::dispatch_cli(raw_args, false)? {
                Some(run) => RootCliOutcome::Lite(run),
                None => RootCliOutcome::Exit,
            })
        }
        other => Err(format!(
            "unknown command '{other}' (run 'monoize --help' for usage)"
        )),
    }
}
