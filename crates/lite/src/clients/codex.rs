mod bundled;
use super::{Action, Client, ClientKind, ClientMode, Error, Format, Plan, files, invalid};
use serde_json::{Value, json};

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::Codex,
    name: "Codex",
    bin: "codex",
    desktop: Some("Codex"),
    ide: Some("openai.chatgpt-"),
    modes: &[ClientMode::Launch, ClientMode::Default],
    options: &["model", "web_search", "reasoning"],
    configure,
};

fn provider(plan: &Plan<'_>, id: &str) -> Result<Value, Error> {
    if plan.signed_in {
        let mut url =
            reqwest::Url::parse(plan.base).map_err(|_| invalid("Check the gateway URL."))?;
        url.path_segments_mut()
            .map_err(|_| invalid("Check the gateway URL."))?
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
    if plan.profile.image_generation == Some(true)
        || plan.catalog.images.iter().any(|name| name == "gpt-image-2")
    {
        entry["http_headers"] = json!({"x-openai-actor-authorization":"monoize"});
    }
    Ok(json!({"model_provider":id,"model_providers":{(id):entry}}))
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
    let profile = plan.target(&path, Format::Toml)?;
    plan.sign_in(&["login", "status"]);
    let mut patch = provider(plan, &id)?;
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
    }
    patch["features"] = json!({"unbounded_connection_retries":false});
    // /model writes the choice into our profile, not into the user's global file.
    // Subsequent launches must not put the old selection back.
    if matches!(plan.action, Action::Launch | Action::Refresh) {
        for key in ["model", "model_reasoning_effort"] {
            if let Some(value) = profile.data.get(key) {
                patch[key] = value.clone();
            }
        }
    }
    plan.launch.args = vec!["--profile".into(), id];
    plan.add(profile, patch)
}
