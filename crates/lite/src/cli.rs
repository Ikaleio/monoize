use super::profiles::write_config;
use std::path::{Path, PathBuf};

pub const HELP: &str = "\
MONOIZE — Database-free 0RTT multi-protocol AI gateway (lite)

Usage: monoize lite [run] [FILE.toml] [OPTIONS]
       monoize lite use PROFILE [-c FILE]
       monoize lite profiles [-c FILE]
       monoize lite check [-c FILE]
       monoize lite init [-c FILE] [--force]
       monoize lite launch CLIENT [CLIENT ARGUMENTS...]
       monoize lite undo CLIENT|--all
       monoize lite install [-c FILE]   Start Lite now and at login
       monoize lite uninstall           Stop Lite and remove it from login
       monoize lite status              Check the background service
       monoize lite service [-c FILE]   Run under a service manager

  -c, --config FILE           Override config discovery
      --listen IP:PORT        Override the listener address
      --profile NAME          Select a profile without editing the file
      --storage MODE          auto (default), tempdir or memory
      --log-format FORMAT     pretty (default) or json
      --no-watch              Reload only on SIGHUP
      --allow-public-no-auth  Permit an unauthenticated non-loopback listener
  -h, --help                  Show this help

Config search: $MONOIZE_LITE_CONFIG, ./monoize-lite.toml, then
$XDG_CONFIG_HOME/monoize/lite.toml (default ~/.config/monoize/lite.toml).";

const STARTER: &str = r#"# Start with `monoize lite`. Keep this listener private.
listen = "127.0.0.1:40550"
storage = "auto" # Use "memory" to keep payloads off disk, or "tempdir" for files.
memory_limit = "auto"
memory_target = "auto"
memory_low = "auto"
memory_recovery_secs = 3
payload_memory_threshold = "1MiB"
worker_threads = 0 # Zero selects the detected default.
max_blocking_threads = 0
image_transform_max_concurrency = 0
image_transform_threads = 0
# http_body_max_bytes = "1GiB"
# responses_ws_message_max_bytes = "128MiB"
# image_transform_max_encoded_bytes = "64MiB"
# image_transform_max_decoded_bytes = "256MiB"
# image_transform_max_pixels = 64000000
watch = true
# Omit advertise_models to relay the caller's model list on a single
# forward_client_key channel with models = ["*"]. An empty list stays local.
advertise_models = ["gpt-5.4"]

# Uncomment to require a separate local gate token.
# [inbound.gate]
# tokens = ["${MONOIZE_GATE_TOKEN}"]

[[upstreams]]
id = "openai"
protocol = "responses"
base_url = "https://api.openai.com"
models = ["*"]
# Send your upstream API key as a Bearer token. To use a fixed credential,
# replace the next line with: api_key_env = "OPENAI_API_KEY"
forward_client_key = true
"#;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LogFormat {
    #[default]
    Pretty,
    Json,
}

#[derive(Clone, Debug, Default)]
pub struct LiteRunArgs {
    pub config: PathBuf,
    pub service: bool,
    pub listen: Option<String>,
    pub profile: Option<String>,
    pub storage: Option<String>,
    pub log_format: LogFormat,
    pub no_watch: bool,
    pub allow_public_no_auth: bool,
}

#[derive(Debug)]
pub enum LiteCommand {
    Run(LiteRunArgs),
    Install {
        config: PathBuf,
    },
    Launch {
        client: monoize_control::ClientKind,
        args: Vec<String>,
    },
    Undo(Option<monoize_control::ClientKind>),
    Uninstall,
    Status,
    Use {
        config: PathBuf,
        profile: String,
    },
    Profiles {
        config: PathBuf,
    },
    Check {
        config: PathBuf,
    },
    Init {
        config: PathBuf,
        force: bool,
    },
    Help,
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn config_home() -> Option<PathBuf> {
    env_path("XDG_CONFIG_HOME").or_else(|| std::env::home_dir().map(|home| home.join(".config")))
}

fn user_config() -> Option<PathBuf> {
    env_path("XDG_CONFIG_HOME")
        .map(|dir| dir.join("monoize"))
        .or_else(monoize_control::config_dir)
        .map(|dir| dir.join("lite.toml"))
}

fn discover_config() -> PathBuf {
    if let Some(path) = env_path("MONOIZE_LITE_CONFIG") {
        return path;
    }
    let local = PathBuf::from("monoize-lite.toml");
    if local.is_file() {
        return local;
    }
    user_config().filter(|path| path.is_file()).unwrap_or(local)
}

fn default_init_config() -> PathBuf {
    env_path("MONOIZE_LITE_CONFIG").unwrap_or_else(|| PathBuf::from("monoize-lite.toml"))
}

fn client_command(mut args: impl Iterator<Item = String>) -> Result<LiteCommand, String> {
    let command = args.next().unwrap();
    let id = args
        .next()
        .ok_or_else(|| format!("lite {command} requires a client"))?;
    if id == "--help" || id == "-h" {
        return Ok(LiteCommand::Help);
    }
    if command == "undo" && args.next().is_some() {
        return Err("Choose one client or use undo --all.".into());
    }
    if command == "undo" && id == "--all" {
        return Ok(LiteCommand::Undo(None));
    }
    let client = serde_json::from_value(id.into())
        .map_err(|_| "Choose claude_code, claude_desktop, codex, omp, pi, opencode, fx or agy.")?;
    Ok(if command == "launch" {
        LiteCommand::Launch {
            client,
            args: args.collect(),
        }
    } else {
        LiteCommand::Undo(Some(client))
    })
}

pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<LiteCommand, String> {
    let mut args = args.into_iter().peekable();
    if matches!(args.peek().map(String::as_str), Some("launch" | "undo")) {
        return client_command(args);
    }
    let command = match args.peek().map(String::as_str) {
        Some(
            "run" | "use" | "profiles" | "check" | "init" | "install" | "uninstall" | "status"
            | "service",
        ) => args.next().unwrap(),
        _ => String::from("run"),
    };
    let run = command == "run";
    let mut options = LiteRunArgs::default();
    let mut config = None;
    let mut profile = None;
    let mut force = false;
    while let Some(arg) = args.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        let mut value = || {
            inline
                .map(str::to_owned)
                .or_else(|| args.next())
                .filter(|v| !v.is_empty() && !v.starts_with('-'))
                .ok_or_else(|| format!("{flag} requires a value"))
        };
        match flag {
            "--help" | "-h" => return Ok(LiteCommand::Help),
            "-c" | "--config"
                if config.is_none() && !matches!(command.as_str(), "status" | "uninstall") =>
            {
                config = Some(PathBuf::from(value()?))
            }
            "--force" if command == "init" && inline.is_none() => force = true,
            "--listen" if run => options.listen = Some(value()?),
            "--profile" if run => options.profile = Some(value()?),
            "--no-watch" if run && inline.is_none() => options.no_watch = true,
            "--allow-public-no-auth" if run && inline.is_none() => {
                options.allow_public_no_auth = true
            }
            "--storage" if run => {
                options.storage = Some(value()?);
            }
            "--log-format" if run => {
                options.log_format = match value()?.as_str() {
                    "pretty" => LogFormat::Pretty,
                    "json" => LogFormat::Json,
                    _ => return Err("--log-format must be pretty or json".into()),
                };
            }
            _ if arg.starts_with('-') => return Err(format!("unexpected option: {arg}")),
            _ if command == "use" && profile.is_none() => profile = Some(arg),
            _ if run && config.is_none() && arg.ends_with(".toml") => {
                config = Some(PathBuf::from(arg))
            }
            _ => return Err(format!("unexpected argument: {arg}")),
        }
    }
    match command.as_str() {
        "status" => return Ok(LiteCommand::Status),
        "uninstall" => return Ok(LiteCommand::Uninstall),
        "install" | "service" => {
            let path = config
                .or_else(|| env_path("MONOIZE_LITE_CONFIG"))
                .or_else(|| {
                    (command == "install")
                        .then(super::install::current_path)
                        .flatten()
                })
                .or_else(user_config)
                .ok_or("Set HOME or XDG_CONFIG_HOME to locate the Lite configuration.")?;
            let config = std::path::absolute(path).map_err(|e| e.to_string())?;
            return Ok(if command == "install" {
                LiteCommand::Install { config }
            } else {
                LiteCommand::Run(LiteRunArgs {
                    config,
                    service: true,
                    ..options
                })
            });
        }
        _ => {}
    }
    let config = config.unwrap_or_else(|| {
        if command == "init" {
            default_init_config()
        } else {
            discover_config()
        }
    });
    Ok(match command.as_str() {
        "use" => LiteCommand::Use {
            config,
            profile: profile.ok_or("lite use requires a profile name")?,
        },
        "profiles" => LiteCommand::Profiles { config },
        "check" => LiteCommand::Check { config },
        "init" => LiteCommand::Init { config, force },
        _ => LiteCommand::Run(LiteRunArgs { config, ..options }),
    })
}

pub fn init_config(path: &Path, force: bool) -> Result<(), String> {
    write_config(path, STARTER, force)
}
