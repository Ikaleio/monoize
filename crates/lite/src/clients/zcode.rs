use super::{
    Client, ClientKind, ClientMode, Error, Format, ModelProfile, Plan, catalog::levels, files,
    invalid,
};
use monoize_core::config::ProviderType;
use serde_json::json;

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::Zcode,
    name: "ZCode",
    bin: "zcode",
    desktop: Some("ZCode"),
    ide: None,
    modes: &[ClientMode::Launch, ClientMode::Beside, ClientMode::Default],
    options: &["model", "reasoning"],
    configure,
};

fn protocol(p: &ModelProfile) -> (&'static str, &'static str) {
    match p.protocol {
        Some(ProviderType::Messages) => ("anthropic-messages", "/v1"),
        Some(ProviderType::Gemini) => ("google-generative-ai", "/v1beta"),
        Some(ProviderType::ChatCompletion) => ("openai-chat-completions", "/v1"),
        _ => ("openai-responses", "/v1"),
    }
}

pub(super) fn has_copy(original: Option<&str>, written: &str, current: &str) -> bool {
    let Ok(last) = Format::Json.parse(written) else {
        return false;
    };
    last["config"]["providerConfigRules"]["providerRules"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["config"]["access"]["apiKey"].as_str())
        .any(|key| {
            !key.is_empty() && !original.unwrap_or_default().contains(key) && current.contains(key)
        })
}

fn configure(plan: &mut Plan<'_>) -> Result<(), Error> {
    let personal = match std::env::var_os("ZCODE_DATA_BASE_DIR") {
        Some(_) => files::directory("ZCODE_DATA_BASE_DIR", ".zcode")?,
        None => files::home()?,
    }
    .join(".zcode/v2/provider_config.json");
    let user = plan.target(&personal, Format::Json)?;
    let prior = &user.data["config"]["providerConfigRules"]["providerRules"];
    let existing = prior.as_array().map(Vec::as_slice).unwrap_or_default();
    if !prior.is_null() && !prior.is_array() {
        return Err(invalid("Fix providerRules in the ZCode provider file."));
    }
    let prefix = plan.free(|name| {
        existing
            .iter()
            .filter_map(|item| item["providerId"].as_str())
            .any(|id| id == name || id.strip_prefix(name).is_some_and(|s| s.starts_with('-')))
    });
    let mut providers = Vec::new();
    let mut rules = Vec::new();
    let mut selected = String::new();
    for (api, suffix) in [
        ("anthropic-messages", "/v1"),
        ("openai-responses", "/v1"),
        ("google-generative-ai", "/v1beta"),
        ("openai-chat-completions", "/v1"),
    ] {
        let mut names = Vec::new();
        let id = format!("{prefix}-{api}");
        for (name, p) in &plan.catalog.models {
            if protocol(p).0 != api {
                continue;
            }
            if name == plan.model {
                selected = id.clone();
            }
            names.push(name);
            if api == "anthropic-messages" && p.web_search == Some(true) {
                let mut properties = json!({"supportsNativeWebSearch":true});
                if p.canonical.starts_with("glm-") {
                    properties["supportsMidConversationSystem"] = true.into();
                }
                rules.push(
                    json!({"providerId":id,"modelId":name,"config":{"properties":properties}}),
                );
            }
        }
        if names.is_empty() {
            continue;
        }
        providers.push(json!({"providerId":id,"providerName":format!("Monoize ({api})"),"config":{
            "group":"standard-personal","access":{"type":"api-key","apiKey":plan.token},
            "api":{"type":api,"baseUrl":format!("{}{suffix}",plan.base)},"personalModelIds":names}}));
    }
    let mut patch = json!({"schemaVersion":1,"config":{"providerConfigRules":{"providerRules":providers},"modelConfigRules":{"providerModelRules":rules,"manualProviderModelRules":[]}}});
    let path = files::private("zcode.json")?;
    plan.launch.env.insert(
        "ZCODE_PERSONAL_PROVIDER_CONFIG_FILE".into(),
        path.display().to_string(),
    );
    let effort = levels(plan.profile);
    let level = plan
        .option("reasoning")
        .or_else(|| {
            effort
                .iter()
                .find(|v| v.as_str() == "high")
                .or_else(|| effort.last())
                .map(String::as_str)
        })
        .unwrap_or("high");
    let selection =
        json!({"providerId":selected,"modelId":plan.model,"options":{"reasoningLevel":level}});
    patch["config"]["defaultModelSelection"] = selection;
    plan.add(plan.target(&path, Format::Json)?, patch.clone())?;
    if plan.settings.mode != ClientMode::Launch {
        if !plan.default_mode() {
            patch["config"]
                .as_object_mut()
                .unwrap()
                .remove("defaultModelSelection");
        }
        if let Some(version) = user.data.get("schemaVersion") {
            if version != 1 {
                return Err(invalid("Use a ZCode v1 provider configuration."));
            }
            patch.as_object_mut().unwrap().remove("schemaVersion");
        }
        if user.data["config"]["modelConfigRules"]
            .get("manualProviderModelRules")
            .is_some()
        {
            patch["config"]["modelConfigRules"]
                .as_object_mut()
                .unwrap()
                .remove("manualProviderModelRules");
        }
        plan.add(user, patch)?;
    }
    Ok(())
}
