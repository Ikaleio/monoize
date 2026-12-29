use super::{Client, ClientKind, ClientMode, Error, Plan};

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::Agy,
    name: "Antigravity",
    bin: "agy",
    desktop: Some("Antigravity"),
    ide: Some("google.google-antigravity-"),
    modes: &[ClientMode::Launch],
    options: &["model"],
    configure,
};

fn configure(plan: &mut Plan<'_>) -> Result<(), Error> {
    // ~/.gemini/config is also used by other Google products. Keep these
    // settings in the child and do not attach to an existing server.
    if !matches!(plan.action, super::Action::App(_)) {
        plan.launch.args = vec![
            "--settings".into(),
            r#"{"modelProvider":""}"#.into(),
            "--no-server".into(),
            "--model".into(),
            plan.model.into(),
        ];
    }
    for (name, value) in [
        ("URL", plan.base),
        ("API_KEY", plan.token.as_str()),
        ("WIRE_PROTOCOL", "genai"),
    ] {
        plan.launch
            .env
            .insert(format!("AGY_LLM_GATEWAY_{name}"), value.into());
    }
    for (option, tier) in [("role_flash_lite", "FLASH_LITE"), ("role_flash", "FLASH")] {
        if let Some(value) = plan.settings.options.get(option) {
            plan.launch
                .env
                .insert(format!("AGY_LLM_GATEWAY_TIER_{tier}"), value.clone());
        }
    }
    if plan.option("role_image").is_some() {
        plan.launch.env.insert(
            "AGY_LLM_GATEWAY_EXTRA_MODELS".into(),
            "gemini-3.1-flash-image".into(),
        );
    }
    Ok(())
}
