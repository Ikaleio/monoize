use super::detect::AppTarget;
use super::{Client, ClientKind, ClientMode, Error, ModelProfile, Plan, files, invalid};
use serde_json::json;

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::ClaudeDesktop,
    name: "Claude Desktop",
    bin: "claude-desktop",
    apps: &[AppTarget::Bundle {
        kind: monoize_control::ClientAppKind::Desktop,
        label: "Claude Desktop",
        names: &["Claude"],
        id: "com.anthropic.claudefordesktop",
        deb: Some("claude-desktop"),
        appx: Some("Claude"),
        launch: false,
    }],
    modes: &[ClientMode::Export],
    options: &[],
    configure,
};

pub(super) fn no_models() -> Error {
    invalid(
        "Add a Claude model visible to this key before exporting a Claude Desktop configuration.",
    )
}

pub(super) fn supported(id: &str, profile: &ModelProfile) -> bool {
    fn claude(name: &str) -> bool {
        name.rsplit('/')
            .next()
            .is_some_and(|id| id.split('.').any(|part| part.starts_with("claude-")))
    }
    // A public Claude-looking alias can redirect to a different model family.
    claude(id) && claude(&profile.canonical)
}

fn configure(plan: &mut Plan<'_>) -> Result<(), Error> {
    let models: Vec<_> = plan
        .catalog
        .models
        .iter()
        .filter(|(id, profile)| supported(id, profile))
        .map(|(id, profile)| {
            if profile.input_limit.is_some_and(|n| n >= 1_000_000) {
                json!({"name":id,"supports1m":true})
            } else {
                json!(id)
            }
        })
        .collect();
    let path = files::private("Claude Desktop - Monoize.json")?;
    plan.json(
        &path,
        &json!({
            "inferenceProvider":"gateway",
            "inferenceGatewayBaseUrl":plan.base,
            "inferenceGatewayApiKey":plan.token,
            "inferenceModels":models,
        }),
    )
}
