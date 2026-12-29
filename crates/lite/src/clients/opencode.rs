use super::{
    Client, ClientKind, ClientMode, Error, Format, ModelProfile, Plan, catalog::levels, files,
    invalid,
};
use monoize_core::config::ProviderType;
use serde_json::{Value, json};
use std::env;

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::Opencode,
    name: "OpenCode",
    bin: "opencode",
    desktop: Some("OpenCode"),
    ide: None,
    modes: &[ClientMode::Launch, ClientMode::Beside, ClientMode::Default],
    options: &["model", "small_model"],
    configure,
};

fn model(profile: &ModelProfile, base: &str) -> Value {
    let package = match profile.protocol {
        Some(ProviderType::Messages) => "anthropic",
        Some(ProviderType::Gemini) => "google",
        Some(ProviderType::ChatCompletion) => "openai-compatible",
        _ => "openai/responses",
    };
    let mut m = json!({"package":format!("@opencode/ai/providers/{package}"),"capabilities":{"tools":true}});
    if let Some(limit) = profile.context_window {
        m["limit"]["context"] = limit.into();
    }
    if let Some(limit) = profile.output_limit {
        m["limit"]["output"] = limit.into();
    }
    if profile.image_input == Some(true) {
        m["capabilities"]["input"] = json!(["text", "image"]);
    }
    let effort = levels(profile);
    if !effort.is_empty() {
        m["capabilities"]["reasoning"] = json!({"supported":true,"effort":effort});
    }
    if package == "google" {
        m["settings"]["baseURL"] = format!("{base}/v1beta").into();
    }
    if package == "openai/responses" && profile.native_compaction == Some(true) {
        m["settings"]["compaction"] = json!({"type":"native"});
    }
    m
}

fn configure(plan: &mut Plan<'_>) -> Result<(), Error> {
    plan.launch.unset_env.push("OPENCODE_CONFIG_CONTENT".into());
    if plan.settings.mode != ClientMode::Launch
        && let Some(name) = ["OPENCODE_CONFIG_CONTENT", "OPENCODE_CONFIG"]
            .into_iter()
            .find(|name| env::var_os(name).is_some())
    {
        return Err(invalid(format!(
            "Unset {name} before changing OpenCode's saved providers."
        )));
    }
    let home = if env::var_os("OPENCODE_CONFIG_DIR").is_some() {
        files::directory("OPENCODE_CONFIG_DIR", ".config/opencode")?
    } else {
        files::directory("XDG_CONFIG_HOME", ".config")?.join("opencode")
    };
    let plain = plan.target(&home.join("opencode.json"), Format::Jsonc)?;
    let comments = plan.target(&home.join("opencode.jsonc"), Format::Jsonc)?;
    let id = plan.free(|id| {
        [&plain, &comments]
            .iter()
            .any(|t| t.data["providers"].get(id).is_some())
    });
    let key = files::private("opencode.key")?;
    plan.owned(&key, plan.token.clone())?;
    let mut provider = json!({"settings":{"apiKey":format!("{{file:{}}}",key.display()),"baseURL":format!("{}/v1",plan.base)}});
    for (name, profile) in &plan.catalog.models {
        provider["models"][name] = model(profile, plan.base);
        if profile.websocket == Some(true) {
            provider["settings"]["transport"] = "websocket".into();
        }
    }
    for name in &plan.catalog.images {
        provider["models"][name] =
            json!({"type":"image","package":"@opencode/ai/providers/openai/images"});
    }
    let mut patch = json!({"providers":{(&id):provider}});
    if plan.settings.mode != ClientMode::Launch {
        let user = if comments.file.source.is_some() || plain.file.source.is_none() {
            comments
        } else {
            plain
        };
        if plan.default_mode() {
            preferences(plan, &id, &mut patch);
        }
        plan.add(user, patch.clone())?;
        patch = json!({});
    }
    preferences(plan, &id, &mut patch);
    let private = files::private("opencode.jsonc")?;
    plan.launch
        .env
        .insert("OPENCODE_CONFIG".into(), private.display().to_string());
    plan.launch.args.push("--standalone".into());
    plan.json(&private, &patch)
}

fn preferences(plan: &Plan<'_>, id: &str, patch: &mut Value) {
    patch["model"] = format!("{id}/{}", plan.model).into();
    if let Some(model) = plan.option("small_model") {
        patch["agents"]["title"]["model"] = format!("{id}/{model}").into();
    }
}
