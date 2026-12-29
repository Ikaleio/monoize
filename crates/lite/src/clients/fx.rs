use super::{
    Client, ClientKind, ClientMode, Error, Format, ModelProfile, Plan, catalog::levels, files,
};
use monoize_core::config::ProviderType;
use serde_json::{Value, json};

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::Fx,
    name: "fx",
    bin: "fx",
    desktop: None,
    ide: None,
    modes: &[ClientMode::Beside, ClientMode::Default],
    options: &["model"],
    configure,
};

fn protocol(profile: &ModelProfile) -> (&'static str, &'static str) {
    match profile.protocol {
        Some(ProviderType::Messages) => ("claude", "anthropic-messages"),
        Some(ProviderType::ChatCompletion) => ("chat", "openai-chat-completions"),
        _ => ("responses", "openai-responses"),
    }
}

fn metadata(profile: &ModelProfile) -> Value {
    let mut data = json!({"supports_tool_use":true});
    if let Some(window) = profile.context_window {
        data["context_window"] = window.into();
    }
    if let Some(output) = profile.output_limit {
        data["max_output_tokens"] = output.into();
    }
    if let Some(vision) = profile.image_input {
        data["supports_vision"] = vision.into();
    }
    for level in levels(profile) {
        data["reasoning_efforts"][&level] = match profile.protocol {
            Some(ProviderType::Messages) => {
                json!({"thinking":{"type":"adaptive"},"output_config":{"effort":level}})
            }
            Some(ProviderType::ChatCompletion) => json!({"reasoning_effort":level}),
            _ => json!({"reasoning":{"effort":level}}),
        };
    }
    data
}

fn configure(plan: &mut Plan<'_>) -> Result<(), Error> {
    let home = files::directory("FX_HOME", ".fx")?;
    let user = plan.target(&home.join("settings.json"), Format::Json)?;
    let id = plan.free(|id| {
        plan.occupied(&home.join(format!("{id}.key")))
            || plan.catalog.models.iter().any(|(_, p)| {
                let name = format!("{id}-{}", protocol(p).0);
                user.data["providers"].get(&name).is_some()
                    || user.data["models"].get(&name).is_some()
            })
    });
    let key_file = format!("{id}.key");
    let key = plan.target(&home.join(&key_file), Format::Private)?;
    plan.add(key, json!(plan.token))?;
    let mut patch = json!({});
    for (model, profile) in &plan.catalog.models {
        let (suffix, wire) = protocol(profile);
        let name = format!("{id}-{suffix}");
        if patch["providers"].get(&name).is_none() {
            patch["providers"][&name] = json!({"protocol":wire,"base_url":format!("{}/v1",plan.base),
                "auth":{"type":"bearer","file":key_file}});
            patch["models"][&name] = model.as_str().into();
        }
        patch["providers"][&name]["model_metadata"][model] = metadata(profile);
    }
    let selected = format!("{id}-{}", protocol(plan.profile).0);
    patch["models"][&selected] = plan.model.into();
    if plan.default_mode() {
        patch["provider"] = selected.as_str().into();
    }
    plan.launch.env.insert("FX_PROVIDER".into(), selected);
    plan.launch.env.insert("FX_MODEL".into(), plan.model.into());
    plan.add(user, patch)
}
