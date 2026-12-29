use super::detect::AppTarget;
use super::{Client, ClientKind, ClientMode, Error, Plan};

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::Agy,
    name: "Antigravity",
    bin: "agy",
    apps: &[
        AppTarget::Bundle {
            kind: monoize_control::ClientAppKind::Desktop,
            label: "Antigravity",
            names: &["Antigravity"],
            id: "com.google.antigravity",
            deb: Some("antigravity-app"),
            appx: None,
            launch: true,
        },
        AppTarget::Bundle {
            kind: monoize_control::ClientAppKind::Ide,
            label: "Antigravity IDE",
            names: &["Antigravity IDE"],
            id: "com.google.antigravity-ide",
            deb: Some("antigravity-ide"),
            appx: None,
            launch: true,
        },
        AppTarget::VsCode("google.google-antigravity-"),
    ],
    modes: &[ClientMode::Launch],
    options: &["model"],
    configure,
};

fn configure(plan: &mut Plan<'_>) -> Result<(), Error> {
    plan.launch.unset_env.extend(
        [
            "MODELS",
            "HEADERS",
            "EXTRA_MODELS",
            "TIER_FLASH_LITE",
            "TIER_FLASH",
            "TIER_PRO",
            "TIER_NEON",
        ]
        .map(|key| format!("AGY_LLM_GATEWAY_{key}")),
    );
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
