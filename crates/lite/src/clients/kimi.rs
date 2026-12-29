use super::detect::AppTarget;
use super::{
    Client, ClientKind, ClientMode, Error, Format, ModelProfile, Plan, catalog::levels, files,
    invalid,
};
use monoize_core::config::ProviderType;
use serde_json::{Value, json};

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::Kimi,
    name: "Kimi Code",
    bin: "kimi",
    apps: &[AppTarget::Bundle {
        kind: monoize_control::ClientAppKind::Desktop,
        label: "Kimi Code",
        names: &["Kimi Code"],
        id: "com.kimi.code.desktop",
        deb: Some("kimi-code"),
        appx: None,
        launch: true,
    }],
    modes: &[ClientMode::Launch, ClientMode::Beside, ClientMode::Default],
    options: &["model", "reasoning"],
    configure,
};

fn protocol(profile: &ModelProfile) -> (&'static str, &'static str) {
    match profile.protocol {
        Some(ProviderType::Messages) => ("anthropic", ""),
        Some(ProviderType::Gemini) => ("google-genai", ""),
        Some(ProviderType::ChatCompletion)
            if matches!(
                profile.canonical.as_str(),
                "k3" | "k2.6" | "kimi-for-coding"
            ) || profile.canonical.starts_with("kimi-") =>
        {
            ("kimi", "/v1")
        }
        Some(ProviderType::ChatCompletion) => ("openai", "/v1"),
        _ => ("openai_responses", "/v1"),
    }
}

fn capabilities(profile: &ModelProfile) -> Vec<&'static str> {
    let mut flags = vec!["tool_use"];
    if profile.image_input == Some(true) {
        flags.push("image_in");
    }
    if profile.canonical == "k3" {
        flags.extend(["thinking", "always_thinking"]);
    } else if profile
        .reasoning_levels
        .as_ref()
        .is_some_and(|l| !l.is_empty())
    {
        flags.push("thinking");
    }
    flags
}

fn configure(plan: &mut Plan<'_>) -> Result<(), Error> {
    let home = files::directory("KIMI_CODE_HOME", ".kimi-code")?;
    let target = plan.target(&home.join("config.toml"), Format::Toml)?;
    if target.data["models"].get("__kimi_env_model__").is_some()
        || target.data["providers"].get("__kimi_env__").is_some()
    {
        return Err(invalid(
            "The Kimi environment provider name is already in use. Rename it before launching.",
        ));
    }
    let (api, suffix) = protocol(plan.profile);
    let env = &mut plan.launch.env;
    env.insert("KIMI_MODEL_NAME".into(), plan.model.into());
    env.insert("KIMI_MODEL_PROVIDER_TYPE".into(), api.into());
    env.insert(
        "KIMI_MODEL_BASE_URL".into(),
        format!("{}{suffix}", plan.base),
    );
    env.insert("KIMI_MODEL_API_KEY".into(), plan.token.clone());
    env.insert(
        "KIMI_MODEL_CAPABILITIES".into(),
        capabilities(plan.profile).join(","),
    );
    if let Some(window) = plan.profile.context_window {
        env.insert("KIMI_MODEL_MAX_CONTEXT_SIZE".into(), window.to_string());
    }
    if let Some(level) = plan.settings.options.get("reasoning") {
        env.insert("KIMI_MODEL_THINKING_EFFORT".into(), level.clone());
    }
    if plan.settings.mode == ClientMode::Launch {
        return Ok(());
    }
    if plan.profile.context_window.is_none() {
        return Err(invalid(
            "Kimi needs a known context window to save this model. Use Launch or select a model with a known window.",
        ));
    }
    let mut patch = json!({});
    for (name, profile) in &plan.catalog.models {
        let Some(window) = profile.context_window else {
            continue;
        };
        let (api, suffix) = protocol(profile);
        let provider = plan.free(|prefix| {
            target.data["providers"]
                .get(format!("{prefix}-{api}"))
                .is_some()
        });
        let provider = format!("{provider}-{api}");
        if patch["providers"].get(&provider).is_none() {
            patch["providers"][&provider] =
                json!({"type":api,"base_url":format!("{}{suffix}",plan.base),"api_key":plan.token});
        }
        let prefix = plan.free(|prefix| {
            target.data["models"]
                .get(alias(prefix, name, plan.model))
                .is_some()
                || patch["models"]
                    .get(alias(prefix, name, plan.model))
                    .is_some()
        });
        let alias = alias(&prefix, name, plan.model);
        let mut model = json!({"provider":provider,"model":name,"max_context_size":window,"capabilities":capabilities(profile)});
        let effort = levels(profile);
        if !effort.is_empty() {
            model["support_efforts"] = json!(effort);
        }
        if name == plan.model {
            if let Some(level) = plan.option("reasoning") {
                model["default_effort"] = Value::from(level);
            }
            if plan.default_mode() {
                patch["default_model"] = json!(alias);
            }
        }
        patch["models"][alias] = model;
    }
    plan.add(target, patch)
}

fn alias(prefix: &str, name: &str, selected: &str) -> String {
    if name == selected {
        prefix.into()
    } else {
        format!("{prefix}-{name}")
    }
}
