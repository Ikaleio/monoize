use super::{Client, ClientKind, ClientMode, Error, Format, Plan, agent, catalog::levels, files};
use serde_json::json;

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::Pi,
    name: "Pi",
    bin: "pi",
    desktop: None,
    ide: None,
    modes: &[ClientMode::Launch, ClientMode::Beside, ClientMode::Default],
    options: &["model", "thinking"],
    configure,
};

const REGISTER: &str = r#"export default function (pi) {
  if (!existsSync(file)) return;
  const provider = JSON.parse(readFileSync(file, 'utf8'));
  for (const model of provider.models) {
    // Pi's extension API needs the defaults its models.json reader supplies for missing limits.
    model.contextWindow ??= 128000;
    model.maxTokens ??= 16384;
    model.reasoning ??= false;
    model.cost = {};
  }
  pi.registerProvider(id, provider);
}"#;

fn configure(plan: &mut Plan<'_>) -> Result<(), Error> {
    let home = files::directory("PI_CODING_AGENT_DIR", ".pi/agent")?;
    let existing = plan.target(&home.join("models.json"), Format::Json)?.data;
    let auth = plan.target(&home.join("auth.json"), Format::Json)?.data;
    let id = plan.free(|id| {
        existing["providers"].get(id).is_some()
            || auth.get(id).is_some()
            || plan.occupied(&home.join("extensions").join(format!("{id}.ts")))
    });
    let models: Vec<_> = plan
        .catalog
        .models
        .iter()
        .map(|(name, p)| {
            let mut m = agent::model(name, p, plan.base);
            let levels = levels(p);
            if !levels.is_empty() {
                for level in ["minimal", "low", "medium", "high", "xhigh", "max"] {
                    if !levels.iter().any(|l| l == level) {
                        m["thinkingLevelMap"][level] = json!(null);
                    } else if matches!(level, "xhigh" | "max") {
                        m["thinkingLevelMap"][level] = level.into();
                    }
                }
                if m["api"] == "anthropic-messages" {
                    m["compat"]["forceAdaptiveThinking"] = true.into();
                }
            }
            m
        })
        .collect();
    let provider =
        json!({"baseUrl":format!("{}/v1",plan.base),"apiKey":plan.token,"models":models});
    agent::register(plan, &home, &id, provider, "pi", REGISTER)?;
    if plan.default_mode() {
        let target = plan.target(&home.join("settings.json"), Format::Json)?;
        plan.add(
            target,
            json!({"defaultProvider":id,"defaultModel":plan.model}),
        )?;
    }
    Ok(())
}
