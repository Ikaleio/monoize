use super::detect::AppTarget;
use super::{Client, ClientKind, ClientMode, Error, Format, Plan, files, invalid};
use serde_json::{Value, json};

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::ClaudeCode,
    name: "Claude Code",
    bin: "claude",
    apps: &[
        AppTarget::VsCode("anthropic.claude-code-"),
        AppTarget::JetBrains,
    ],
    modes: &[ClientMode::Launch, ClientMode::Default],
    options: &["model"],
    configure,
};

fn headers(source: &str) -> String {
    source
        .lines()
        .filter(|line| {
            !line.split_once(':').is_some_and(|(k, _)| {
                k.trim().eq_ignore_ascii_case("authorization")
                    || k.trim().eq_ignore_ascii_case("x-api-key")
            })
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn configure(plan: &mut Plan<'_>) -> Result<(), Error> {
    let path = files::directory("CLAUDE_CONFIG_DIR", ".claude")?.join("settings.json");
    let user = plan.target(&path, Format::Json)?;
    let old = &user.data["env"];
    plan.launch.unset_env.extend(
        [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_CUSTOM_HEADERS",
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_MODEL",
        ]
        .map(String::from),
    );
    let mut env = json!({
        "ANTHROPIC_BASE_URL":plan.base,
        "ANTHROPIC_MODEL":plan.model,
        "CLAUDE_CODE_GATEWAY_HINT_HEADERS":"1",
        "CLAUDE_CODE_ENABLE_FINE_GRAINED_TOOL_STREAMING":"1"
    });
    for vendor in [
        "BEDROCK",
        "MANTLE",
        "VERTEX",
        "FOUNDRY",
        "ANTHROPIC_AWS",
        "ANTHROPIC_GOOGLE_CLOUD",
    ] {
        let key = format!("CLAUDE_CODE_USE_{vendor}");
        if old[&key] == "1" {
            if plan.default_mode() {
                return Err(invalid(format!(
                    "Unset {key} in Claude Code before changing its default."
                )));
            }
            env[&key] = "0".into();
        }
        plan.launch.unset_env.push(key);
    }
    if let Some(limit) = plan.catalog.context_ceiling(plan.settings, plan.profile) {
        env["CLAUDE_CODE_MAX_CONTEXT_TOKENS"] = limit.to_string().into();
    }
    let mut patch = json!({});
    let mut custom = headers(old["ANTHROPIC_CUSTOM_HEADERS"].as_str().unwrap_or_default());
    if plan.sign_in(&["auth", "status", "--json"])?
        && old["ANTHROPIC_AUTH_TOKEN"]
            .as_str()
            .is_none_or(str::is_empty)
    {
        if !custom.is_empty() {
            custom.push('\n');
        }
        custom.push_str(&format!("Authorization: Bearer {}", plan.token));
        for key in ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"] {
            if !old[key].is_null() {
                env[key] = Value::from("");
            }
        }
    } else {
        env["ANTHROPIC_AUTH_TOKEN"] = json!(plan.token);
    }
    if !custom.is_empty() || !old["ANTHROPIC_CUSTOM_HEADERS"].is_null() {
        env["ANTHROPIC_CUSTOM_HEADERS"] = custom.into();
    }
    if user.data.get("apiKeyHelper").is_some() {
        patch["apiKeyHelper"] = json!("");
    }
    for (id, key) in [
        ("role_web", "CLAUDE_CODE_WEB_SEARCH_MODEL"),
        ("role_haiku", "ANTHROPIC_DEFAULT_HAIKU_MODEL"),
        ("role_sonnet", "ANTHROPIC_DEFAULT_SONNET_MODEL"),
        ("role_opus", "ANTHROPIC_DEFAULT_OPUS_MODEL"),
        ("role_fable", "ANTHROPIC_DEFAULT_FABLE_MODEL"),
        ("role_subagent", "CLAUDE_CODE_SUBAGENT_MODEL"),
    ] {
        if let Some(value) = plan.option(id) {
            env[key] = value.into();
        }
    }
    patch["env"] = env;
    let private = files::private("claude.json")?;
    plan.launch.args = vec!["--settings".into(), private.display().to_string()];
    plan.json(&private, &patch)?;
    if plan.default_mode() {
        plan.add(user, patch)?;
    }
    Ok(())
}
