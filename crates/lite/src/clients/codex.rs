use super::detect::AppTarget;
mod bundled;
use super::{Action, Client, ClientKind, ClientMode, Error, Format, Plan, files, invalid};
pub(super) use bundled::cached_version;
use serde_json::{Value, json};

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::Codex,
    name: "Codex",
    bin: "codex",
    apps: &[
        AppTarget::Bundle {
            kind: monoize_control::ClientAppKind::Desktop,
            label: "ChatGPT (Codex)",
            names: &["ChatGPT", "Codex"],
            id: "com.openai.codex",
            deb: None,
            appx: Some("OpenAI.Codex"),
            launch: false,
        },
        AppTarget::VsCode("openai.chatgpt-"),
    ],
    modes: &[ClientMode::Launch, ClientMode::Beside, ClientMode::Default],
    options: &["model", "web_search", "reasoning"],
    configure,
};

fn provider(plan: &Plan<'_>, id: &str, builtin: bool) -> Result<Value, Error> {
    if builtin {
        let mut url = reqwest::Url::parse(plan.base).expect("validated gateway URL");
        url.path_segments_mut()
            .expect("HTTP base URL")
            .pop_if_empty()
            .extend(["c", &plan.token, "v1"]);
        return Ok(json!({"model_provider":"openai","openai_base_url":url.as_str()}));
    }
    let mut entry = json!({
        "name":"Monoize", "base_url":format!("{}/v1",plan.base),
        "experimental_bearer_token":plan.token,"model_catalog_url":format!("{}/v1/models",plan.base),
    });
    if plan.profile.native_compaction == Some(true) {
        entry["capabilities"] = json!({"remote_compaction":"v2"});
    }
    if plan.option("role_image").is_some()
        || plan
            .catalog
            .image_targets()
            .any(|name| name == "gpt-image-2")
    {
        entry["http_headers"] = json!({"x-openai-actor-authorization":"monoize"});
    }
    Ok(json!({"model_provider":id,"model_providers":{(id):entry}}))
}

fn beside(plan: &mut Plan<'_>, id: &str) -> Result<Value, Error> {
    let mut patch = provider(plan, id, false)?;
    patch.as_object_mut().unwrap().remove("model_provider");
    let entry = &mut patch["model_providers"][id];
    entry["wire_api"] = "responses".into();
    entry["requires_openai_auth"] = false.into();
    #[cfg(unix)]
    {
        let key = files::private("codex.key")?;
        plan.owned(&key, plan.token.clone())?;
        entry
            .as_object_mut()
            .unwrap()
            .remove("experimental_bearer_token");
        entry["auth"] = json!({"command":"/bin/cat","args":[key]});
    }
    Ok(patch)
}

// The desktop provider picker changes only the pointer. Removing its target
// without the pointer would leave every Codex app unable to start.
pub(super) fn restore_selection(before: &Value, last: &Value, now: &Value, patch: &mut Value) {
    if let Some(id) = now["model_provider"].as_str()
        && last["model_provider"] != id
        && last["model_providers"].get(id).is_some()
        && before["model_providers"].get(id).is_none()
    {
        for field in ["model_provider", "model"] {
            patch[field] = before[field].clone();
        }
    }
}

fn configure(plan: &mut Plan<'_>) -> Result<(), Error> {
    let home = files::directory("CODEX_HOME", ".codex")?;
    let user = plan.target(&home.join("config.toml"), Format::Toml)?;
    let id = plan.free(|id| {
        user.data["model_providers"].get(id).is_some()
            || user.data["profiles"].get(id).is_some()
            || plan.occupied(&home.join(format!("{id}.config.toml")))
    });
    let path = home.join(format!("{id}.config.toml"));
    plan.sign_in(&["login", "status"])?;
    let shared = plan.settings.mode == ClientMode::Beside;
    let mut patch = if shared && !plan.signed_in {
        json!({"model_provider":id})
    } else {
        provider(plan, &id, plan.signed_in)?
    };
    if let Some(path) = bundled::catalog(plan)? {
        patch["model_catalog_json"] = json!(path);
    }
    patch["model"] = plan.model.into();
    for (id, key) in [
        ("web_search", "web_search"),
        ("reasoning", "model_reasoning_effort"),
        ("role_review", "review_model"),
    ] {
        if let Some(value) = plan.option(id) {
            patch[key] = value.into();
        }
    }
    if let Some(value) = plan.option("role_subagent") {
        patch["agents"]["default_subagent_model"] = value.into();
    }
    if plan.default_mode() {
        plan.add(user, patch.clone())?;
    } else if shared {
        if user.data.get("model_catalog_json").is_some() {
            return Err(invalid(
                "The existing Codex model_catalog_json overrides provider catalogs. Use Launch instead.",
            ));
        }
        let entry = beside(plan, &id)?;
        plan.add(user, entry)?;
    }
    patch["features"] = json!({"unbounded_connection_retries":false});
    // /model writes the choice into our profile, not into the user's global file.
    // Subsequent launches must not put the old selection back.
    if matches!(plan.action, Action::Launch | Action::Refresh)
        && let Some(source) = files::contents(&path)?
    {
        let profile = Format::Toml.parse(&source)?;
        for key in ["model", "model_reasoning_effort"] {
            if let Some(value) = profile.get(key) {
                patch[key] = value.clone();
            }
        }
    }
    plan.launch.args = vec!["--profile".into(), id];
    plan.owned(&path, Format::Toml.apply("", &patch)?)
}

pub(super) fn clear_cache() -> Result<(), Error> {
    files::remove_owned(&files::private(bundled::CACHE)?)
}
