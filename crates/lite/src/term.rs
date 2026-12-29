use super::CompiledLiteSnapshot;
use super::profiles::LiteProfileSummary;
use comfy_table::{
    Cell, CellAlignment, ContentArrangement, ContentLineStyle, LineStyle, Row, Table, TableStyle,
    presets::UTF8_FULL,
};
use monoize_core::monoize_routing::{MonoizeProvider, MonoizeProviderType, ResponsesTransport};
use std::fmt::Write;
use std::io::{self, IsTerminal};
use std::path::Path;
use yansi::{Color, Condition, Style};

pub const BOLD_WHITE: Style = Style::new().fg(Color::BrightWhite).bold();
pub const BRAND_CYAN: Style = Style::new().fg(Color::Fixed(45)).bold();
pub const CYAN: Style = Style::new().fg(Color::Fixed(81));
pub const EMERALD: Style = Style::new().fg(Color::Fixed(48)).bold();
pub const GREEN: Style = Style::new().fg(Color::Fixed(78));
pub const VIOLET: Style = Style::new().fg(Color::Fixed(141)).bold();
pub const MAGENTA: Style = Style::new().fg(Color::Fixed(177));
pub const AMBER: Style = Style::new().fg(Color::Fixed(214)).bold();
pub const CORAL: Style = Style::new().fg(Color::Fixed(203)).bold();
pub const SLATE: Style = Style::new().fg(Color::Fixed(243));

const PLAIN_COLUMNS: TableStyle = TableStyle::new();
const ROUNDED_PANEL: TableStyle = TableStyle::new()
    .top_border(LineStyle::new('╭', '─', '─', '╮'))
    .header_lines(ContentLineStyle::none().left('│').right('│'))
    .header_separator(LineStyle::new('├', '─', '─', '┤'))
    .content_lines(ContentLineStyle::none().left('│').right('│'))
    .bottom_border(LineStyle::new('╰', '─', '─', '╯'));
const ROUNDED_TABLE: TableStyle = UTF8_FULL
    .with_rounded_corners()
    .with_solid_inner_borders()
    .header_separator(LineStyle::new('├', '─', '┼', '┤'));

pub fn cond(ansi: bool) -> Condition {
    if ansi {
        Condition::ALWAYS
    } else {
        Condition::NEVER
    }
}

/// Determines whether ANSI color output should be enabled for a stream.
pub fn color_enabled(is_tty: bool) -> bool {
    if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    for force in ["FORCE_COLOR", "CLICOLOR_FORCE"] {
        if let Some(val) = std::env::var_os(force)
            && !val.is_empty()
            && val != "0"
        {
            return true;
        }
    }
    is_tty && std::env::var("TERM").as_deref() != Ok("dumb")
}

pub fn stdout_color() -> bool {
    color_enabled(io::stdout().is_terminal())
}

pub fn stderr_color() -> bool {
    color_enabled(io::stderr().is_terminal())
}

pub fn styled<T>(value: T, style: Style, ansi: bool) -> yansi::Painted<T> {
    yansi::Painted {
        value,
        style: style.whenever(cond(ansi)),
    }
}

pub fn format_cli_error(message: &str, ansi: bool) -> String {
    format!("{} {message}", styled("✗ error:", CORAL, ansi))
}

fn write_brand_header(out: &mut String, subtitle: &str, ansi: bool) {
    let _ = writeln!(
        out,
        "{} {}  {}",
        styled("◈ MONOIZE", BRAND_CYAN, ansi),
        styled(concat!("v", env!("CARGO_PKG_VERSION")), SLATE, ansi),
        styled(subtitle, SLATE, ansi),
    );
}

pub fn render_root_help(ansi: bool) -> String {
    let mut out = String::with_capacity(1400);
    write_brand_header(
        &mut out,
        "— Multi-protocol 0RTT AI API gateway & protocol router",
        ansi,
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "{}", styled("USAGE", BOLD_WHITE, ansi));
    for (cmd, args) in [
        ("monoize serve", "[--help]"),
        ("monoize lite", "[run] [FILE.toml] [OPTIONS]"),
        ("monoize <COMMAND>", "--help"),
    ] {
        let _ = writeln!(
            out,
            "  {} {}",
            styled(cmd, CYAN, ansi),
            styled(args, SLATE, ansi)
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "{}", styled("COMMANDS", BOLD_WHITE, ansi));
    let mut cmds = Table::new();
    cmds.load_style(PLAIN_COLUMNS)
        .set_content_arrangement(ContentArrangement::Dynamic);
    for (cmd, arg, desc) in [
        (
            "serve",
            "",
            "Start full multi-tenant gateway & web dashboard (SQLite / PostgreSQL)",
        ),
        (
            "lite",
            "[FILE.toml]",
            "Start database-free TOML sidecar / 0RTT edge relay",
        ),
        (
            "lite use",
            "<PROFILE>",
            "Switch active profile in Lite TOML config (live-reloads running instance)",
        ),
        (
            "lite profiles",
            "",
            "List configured Lite profiles and active routing summary",
        ),
        (
            "lite check",
            "",
            "Validate Lite TOML configuration, environment variables, and policies",
        ),
        (
            "lite init",
            "",
            "Create a starter monoize-lite.toml configuration file",
        ),
        ("lite install", "[-c FILE]", "Start Lite now and at login"),
        (
            "lite launch",
            "CLIENT [ARGS...]",
            "Run a coding client through Lite",
        ),
        (
            "lite undo",
            "CLIENT|--all",
            "Restore client settings, even offline",
        ),
        ("lite uninstall", "", "Stop Lite and remove it from login"),
        ("lite status", "", "Check the background service"),
    ] {
        let left = if arg.is_empty() {
            styled(cmd, CYAN, ansi).to_string()
        } else {
            format!("{} {}", styled(cmd, CYAN, ansi), styled(arg, VIOLET, ansi))
        };
        cmds.add_row(Row::from(vec![
            Cell::new(format!(" {left}")),
            Cell::new(desc),
        ]));
    }
    let _ = writeln!(out, "{}", cmds.trim_fmt());
    let _ = writeln!(out);
    let _ = writeln!(out, "{}", styled("OPTIONS", BOLD_WHITE, ansi));
    let mut opts = Table::new();
    opts.load_style(PLAIN_COLUMNS)
        .set_content_arrangement(ContentArrangement::Dynamic);
    for (flag, desc) in [
        ("-h, --help", "Show this help message"),
        ("-V, --version", "Print version information"),
    ] {
        opts.add_row(Row::from(vec![
            Cell::new(format!(" {}", styled(flag, CYAN, ansi))),
            Cell::new(desc),
        ]));
    }
    let _ = write!(out, "{}", opts.trim_fmt());
    out
}

pub fn render_serve_help(ansi: bool) -> String {
    let mut out = String::with_capacity(1100);
    write_brand_header(
        &mut out,
        "— Full multi-tenant gateway & web dashboard (serve)",
        ansi,
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "{}", styled("USAGE", BOLD_WHITE, ansi));
    let _ = writeln!(
        out,
        "  {} {}",
        styled("monoize serve", CYAN, ansi),
        styled("[--help]", SLATE, ansi)
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "{}", styled("ENVIRONMENT", BOLD_WHITE, ansi));
    let mut envs = Table::new();
    envs.load_style(PLAIN_COLUMNS)
        .set_content_arrangement(ContentArrangement::Dynamic);
    for (name, desc) in [
        ("MONOIZE_LISTEN", "Listener address (default: 0.0.0.0:8080)"),
        (
            "MONOIZE_DATABASE_DSN",
            "Database URL (default: sqlite://./data/monoize.db?mode=rwc)",
        ),
        (
            "MONOIZE_NODE_ROLE",
            "Cluster node role: primary (default) or replica",
        ),
        (
            "MONOIZE_PRIMARY_INTERNAL_URL",
            "Primary node base URL when running as replica",
        ),
        (
            "MONOIZE_REPLICA_TOKEN",
            "Shared cluster token (>= 32 chars) for replica sync & metering",
        ),
        (
            "MONOIZE_REQUEST_LOG_SPOOL_DIR",
            "Durable request-log spool directory (default: ./data/request-log-spool)",
        ),
        (
            "RUST_LOG",
            "Log filter directive (default: info,monoize=debug)",
        ),
    ] {
        envs.add_row(Row::from(vec![
            Cell::new(format!(" {}", styled(name, CYAN, ansi))),
            Cell::new(desc),
        ]));
    }
    let _ = write!(out, "{}", envs.trim_fmt());
    out
}

pub fn render_help(ansi: bool) -> String {
    let mut out = String::with_capacity(1400);
    write_brand_header(
        &mut out,
        "— Database-free 0RTT multi-protocol AI gateway (lite)",
        ansi,
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "{}", styled("USAGE", BOLD_WHITE, ansi));
    for (cmd, args) in [
        ("monoize lite", "[run] [FILE.toml] [OPTIONS]"),
        ("monoize lite use", "<PROFILE> [-c FILE]"),
        ("monoize lite profiles", "[-c FILE]"),
        ("monoize lite check", "[-c FILE]"),
        ("monoize lite init", "[-c FILE] [--force]"),
        ("monoize lite launch", "CLIENT [ARGS...]"),
        ("monoize lite undo", "CLIENT|--all"),
        ("monoize lite install", "[-c FILE]   Start now and at login"),
        ("monoize lite uninstall", "Stop and remove from login"),
        ("monoize lite status", "Check the background service"),
        (
            "monoize lite service",
            "[-c FILE]   Run under a service manager",
        ),
    ] {
        let _ = writeln!(
            out,
            "  {} {}",
            styled(cmd, CYAN, ansi),
            styled(args, SLATE, ansi)
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "{}", styled("OPTIONS", BOLD_WHITE, ansi));

    let mut opts = Table::new();
    opts.load_style(PLAIN_COLUMNS)
        .set_content_arrangement(ContentArrangement::Dynamic);
    for (flag, arg, desc) in [
        ("-c, --config", "FILE", "Override config discovery"),
        ("--listen", "IP:PORT", "Override the listener address"),
        (
            "--profile",
            "NAME",
            "Select a profile without editing the file",
        ),
        (
            "--storage",
            "MODE",
            "Payload storage: auto (default), tempdir or memory",
        ),
        (
            "--log-format",
            "FMT",
            "Log output: pretty (default) or json",
        ),
        ("--no-watch", "", "Reload only on SIGHUP"),
        (
            "--allow-public-no-auth",
            "",
            "Permit an unauthenticated non-loopback listener",
        ),
        ("-h, --help", "", "Show this help"),
    ] {
        let left = if arg.is_empty() {
            styled(flag, CYAN, ansi).to_string()
        } else {
            format!("{} {}", styled(flag, CYAN, ansi), styled(arg, VIOLET, ansi))
        };
        opts.add_row(Row::from(vec![
            Cell::new(format!(" {left}")),
            Cell::new(desc),
        ]));
    }
    let _ = writeln!(out, "{}", opts.trim_fmt());
    let _ = writeln!(out);
    let _ = writeln!(out, "{}", styled("CONFIG DISCOVERY", BOLD_WHITE, ansi));
    let _ = write!(
        out,
        "  {}",
        styled(
            "$MONOIZE_LITE_CONFIG -> ./monoize-lite.toml -> $XDG_CONFIG_HOME/monoize/lite.toml",
            SLATE,
            ansi,
        )
    );
    out
}

pub fn render_init(path: &Path, ansi: bool) -> String {
    let display = path.display();
    format!(
        "{} {}\n  {} {}",
        styled("✓ Initialized", EMERALD, ansi),
        styled(&display, BOLD_WHITE, ansi),
        styled("Next:", SLATE, ansi),
        styled(format!("monoize lite -c {display}"), CYAN, ansi)
    )
}

pub fn render_use(profile: &str, path: &Path, ansi: bool) -> String {
    format!(
        "{} {} {} {}",
        styled("✓ Active profile", EMERALD, ansi),
        styled("->", SLATE, ansi),
        styled(profile, VIOLET, ansi),
        styled(format!("({})", path.display()), SLATE, ansi)
    )
}

pub fn render_profiles(path: &Path, profiles: &[LiteProfileSummary], ansi: bool) -> String {
    if profiles.is_empty() {
        return format!(
            "{} no [profiles.<name>] entries defined in {}",
            styled("○", SLATE, ansi),
            path.display()
        );
    }
    let mut table = Table::new();
    table
        .load_style(ROUNDED_TABLE)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(Row::from(vec![
            Cell::new(styled("Profile", BOLD_WHITE, ansi).to_string()),
            Cell::new(styled("State", BOLD_WHITE, ansi).to_string()),
            Cell::new(styled("Upstreams", BOLD_WHITE, ansi).to_string()),
            Cell::new(styled("Redirects", BOLD_WHITE, ansi).to_string())
                .set_alignment(CellAlignment::Right),
        ]));
    for item in profiles {
        let profile_cell = if item.active {
            format!(
                "{} {}",
                styled("●", EMERALD, ansi),
                styled(&item.name, VIOLET, ansi)
            )
        } else {
            format!(
                "{} {}",
                styled("○", SLATE, ansi),
                styled(&item.name, BOLD_WHITE, ansi)
            )
        };
        let state_cell = if item.active {
            styled("active", EMERALD, ansi).to_string()
        } else {
            styled("standby", SLATE, ansi).to_string()
        };
        let upstreams = if item.upstreams.is_empty() {
            styled("global", SLATE, ansi).to_string()
        } else {
            styled(item.upstreams.join(", "), CYAN, ansi).to_string()
        };
        let redirects = styled(item.redirect_count, MAGENTA, ansi).to_string();
        table.add_row(Row::from(vec![
            Cell::new(profile_cell),
            Cell::new(state_cell),
            Cell::new(upstreams),
            Cell::new(redirects).set_alignment(CellAlignment::Right),
        ]));
    }
    table.trim_fmt()
}

fn provider_protocol_tag(provider: &MonoizeProvider) -> &'static str {
    match provider.channels.first().map(|c| c.provider_type) {
        Some(MonoizeProviderType::Urp) => "urp",
        Some(MonoizeProviderType::Responses) => "responses",
        Some(MonoizeProviderType::Messages) => "messages",
        Some(MonoizeProviderType::ChatCompletion) => "chat",
        Some(MonoizeProviderType::Gemini) => "gemini",
        Some(MonoizeProviderType::OpenaiImage | MonoizeProviderType::OpenrouterImage) => "image",
        Some(MonoizeProviderType::Replicate) => "replicate",
        Some(MonoizeProviderType::SystemOne) => "system1",
        Some(MonoizeProviderType::OpenaiDecisions | MonoizeProviderType::OpenrouterDecisions) => {
            "decisions"
        }
        None => "empty",
    }
}

fn provider_chip(provider: &MonoizeProvider, ansi: bool) -> String {
    let proto = provider_protocol_tag(provider);
    let has_ws = provider.channels.iter().any(|c| {
        c.provider_type == MonoizeProviderType::Responses
            && c.responses
                .as_ref()
                .is_none_or(|r| r.transport != ResponsesTransport::Http)
    });
    let passthrough = provider.channels.iter().any(|c| c.forward_client_key);
    let mut tags = vec![proto];
    if has_ws {
        tags.push("ws");
    }
    if passthrough {
        tags.push("passthrough");
    }
    format!(
        "{} {}",
        styled(&provider.id, BOLD_WHITE, ansi),
        styled(format!("({})", tags.join(" · ")), CYAN, ansi)
    )
}

/// Renders a Rich-style rounded HUD panel for `monoize lite check` and server startup.
pub fn render_hud(
    snapshot: &CompiledLiteSnapshot,
    config_path: Option<&Path>,
    check_only: bool,
    ansi: bool,
) -> String {
    let profile = snapshot.active_profile.as_deref().unwrap_or("default");
    let storage = &snapshot.options.storage;
    let plan = snapshot.options.resources();
    let reload = if snapshot.watch {
        "watch + SIGHUP"
    } else {
        "SIGHUP"
    };
    let title = if check_only {
        format!(
            "{}  {} {}  {} {}",
            styled("✓ CONFIG VALID", EMERALD, ansi),
            styled("mode:", SLATE, ansi),
            styled("lite", CYAN, ansi),
            styled("profile:", SLATE, ansi),
            styled(profile, VIOLET, ansi),
        )
    } else {
        format!(
            "{} {}  {} {}  {} {}",
            styled("◈ MONOIZE", BRAND_CYAN, ansi),
            styled(concat!("v", env!("CARGO_PKG_VERSION")), SLATE, ansi),
            styled("mode:", SLATE, ansi),
            styled("lite", CYAN, ansi),
            styled("profile:", SLATE, ansi),
            styled(profile, VIOLET, ansi),
        )
    };
    let mode_summary = format!(
        "{} {}  {}  {} {}",
        styled("storage:", SLATE, ansi),
        styled(storage, CYAN, ansi),
        styled("·", SLATE, ansi),
        styled("reload:", SLATE, ansi),
        styled(reload, GREEN, ansi),
    );

    let prefix = snapshot.inbound.path_prefix().unwrap_or("");
    let url = format!("http://{}{prefix}", snapshot.listen);
    let badges: Vec<String> = snapshot
        .inbound
        .security_badges()
        .into_iter()
        .map(|b| {
            let style = if b.starts_with("stealth") {
                AMBER
            } else {
                GREEN
            };
            styled(format!("[{b}]"), style, ansi).to_string()
        })
        .collect();
    let listen_val = format!("{}  {}", styled(&url, CYAN, ansi), badges.join(" "));

    let sep = format!("  {}  ", styled("·", SLATE, ansi));
    let upstreams_val = snapshot
        .providers
        .iter()
        .map(|p| provider_chip(p, ansi))
        .collect::<Vec<_>>()
        .join(&sep);

    let redirects = snapshot.runtime_config.global_model_redirects.len();
    let advertised = snapshot.advertise_models.len();
    let ssrf = if snapshot.runtime_config.ssrf_policy.is_enabled() {
        styled("ssrf:guarded", GREEN, ansi)
    } else {
        styled("ssrf:off", AMBER, ansi)
    };
    let routing_val = format!(
        "{} advertised  {}  {} redirects  {}  {ssrf}",
        styled(advertised, BOLD_WHITE, ansi),
        styled("·", SLATE, ansi),
        styled(redirects, MAGENTA, ansi),
        styled("·", SLATE, ansi),
    );

    let mut panel = Table::new();
    panel
        .load_style(ROUNDED_PANEL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(Row::from(vec![Cell::new(title), Cell::new(mode_summary)]));
    panel.add_row(Row::from(vec![
        Cell::new(styled("Resources", SLATE, ansi).to_string()),
        Cell::new(format!("{} CPUs · {} / {} MiB target / limit · {} workers · {} blocking · {} images × {} threads",
            plan.cpus, plan.memory_target_bytes >> 20, plan.memory_limit_bytes >> 20,
            plan.workers.worker_threads, plan.workers.max_blocking_threads,
            plan.image_transform_max_concurrency, plan.image_transform_threads)),
    ]));
    if let Some(path) = config_path {
        panel.add_row(Row::from(vec![
            Cell::new(styled("Config", SLATE, ansi).to_string()),
            Cell::new(styled(path.display(), SLATE, ansi).to_string()),
        ]));
    }
    panel.add_row(Row::from(vec![
        Cell::new(styled("Listen", SLATE, ansi).to_string()),
        Cell::new(listen_val),
    ]));
    panel.add_row(Row::from(vec![
        Cell::new(styled("Upstreams", SLATE, ansi).to_string()),
        Cell::new(upstreams_val),
    ]));
    panel.add_row(Row::from(vec![
        Cell::new(styled("Routing", SLATE, ansi).to_string()),
        Cell::new(routing_val),
    ]));
    panel.trim_fmt()
}
