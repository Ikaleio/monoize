use super::{
    Client, ClientKind, ClientMode, Error, Format, Plan, agent, catalog::levels, files, invalid,
};
use monoize_core::config::ProviderType;
use serde_json::json;
use std::path::{Path, PathBuf};

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::Omp,
    name: "OMP",
    bin: "omp",
    apps: &[],
    modes: &[ClientMode::Launch, ClientMode::Beside, ClientMode::Default],
    options: &[
        "model",
        "thinking",
        "role_smol",
        "role_slow",
        "role_tiny",
        "role_vision",
        "role_plan",
        "role_commit",
        "role_memory",
        "role_task",
        "role_advisor",
        "role_widget",
        "role_web",
        "role_judge",
    ],
    configure,
};

// OMP's ordinary extension registration treats Anthropic providers as OAuth.
// Delegate just those models to its native API-key transport instead.
const REGISTER: &str = r#"import {streamSimple} from '@oh-my-pi/pi-ai';
import {buildModel} from '@oh-my-pi/pi-catalog/build';
export default function (pi) {
  if (!existsSync(file)) return;
  const provider = JSON.parse(readFileSync(file, 'utf8'));
  const api = id + '-messages';
  const {models} = provider;
  pi.registerProvider(id, {
    ...provider, api,
    models: models.map(model => model.api === 'anthropic-messages' ? {...model, api} : model),
    streamSimple(model, context, options) {
      const source = models.find(m => m.id === model.id);
      const native = buildModel({cost: {}, ...source, provider: id, isOAuth: false});
      return streamSimple(native, context, {...options, isOAuth: false});
    }
  });
}"#;

fn yaml(dir: &Path, name: &str) -> PathBuf {
    let short = dir.join(format!("{name}.yml"));
    let long = dir.join(format!("{name}.yaml"));
    if !short.exists() && long.exists() {
        long
    } else {
        short
    }
}

fn configure(plan: &mut Plan<'_>) -> Result<(), Error> {
    let root = std::env::var("PI_CONFIG_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ".omp".into());
    let profile = std::env::var("OMP_PROFILE")
        .or_else(|_| std::env::var("PI_PROFILE"))
        .unwrap_or_default();
    let home = if profile.is_empty() {
        files::directory("PI_CODING_AGENT_DIR", &format!("{root}/agent"))?
    } else {
        files::home()?
            .join(root)
            .join("profiles")
            .join(profile)
            .join("agent")
    };
    let source = files::read(&yaml(&home, "models"))?
        .source
        .unwrap_or_default();
    let doc = source
        .parse::<yaml_edit::Document>()
        .map_err(|_| invalid("Fix the OMP model list before adding a provider."))?;
    let providers = doc.get_mapping("providers");
    let id = plan.free(|id| {
        providers.as_ref().is_some_and(|p| p.contains_key(id))
            || plan.occupied(&home.join("extensions").join(format!("{id}.ts")))
    });
    let mut socket = false;
    let mut models: Vec<_> = plan
        .catalog
        .models
        .iter()
        .map(|(name, p)| {
            let mut m = agent::model(name, p, plan.base);
            let levels = levels(p);
            let anthropic = p.protocol == Some(ProviderType::Messages);
            socket |= p.websocket == Some(true);
            if !levels.is_empty()
                && matches!(
                    p.protocol,
                    Some(ProviderType::Responses | ProviderType::Messages)
                )
            {
                let mode = if anthropic {
                    "anthropic-adaptive"
                } else {
                    "effort"
                };
                m["thinking"] = json!({"mode":mode,"efforts":levels});
            }
            if p.native_compaction == Some(true) {
                if anthropic {
                    m["compat"] = json!({"supportsServerCompaction":true});
                    m["remoteCompaction"] = json!({"enabled":true,"api":"anthropic-messages"});
                } else {
                    m["remoteCompaction"] = json!({"enabled":true,"v2StreamingEnabled":true});
                }
            }
            m
        })
        .collect();
    for image in &plan.catalog.images {
        models.push(json!({"id":image,"kind":"image","api":"openai-responses"}));
    }
    let mut provider =
        json!({"baseUrl":format!("{}/v1",plan.base),"apiKey":plan.token,"models":models});
    if socket {
        provider["rules"] = json!({"supports-websockets":true});
    }
    agent::register(plan, &home, &id, provider, "omp", REGISTER)?;
    preferences(plan, &home, &id)
}

fn preferences(plan: &mut Plan<'_>, home: &Path, id: &str) -> Result<(), Error> {
    let mut roles = json!({});
    for (key, model) in &plan.settings.options {
        if let Some(role) = key.strip_prefix("role_") {
            roles[role] = format!("{id}/{model}").into();
        }
    }
    if plan.default_mode() {
        roles["default"] = plan.launch.args.last().unwrap().as_str().into();
        let target = plan.target(&yaml(home, "config"), Format::Yaml)?;
        plan.add(target, json!({"modelRoles":roles}))?;
        roles = json!({});
    }
    let mut overlay = json!({});
    // Scope transport and tool choices to our process, never to the user's other providers.
    if plan.profile.websocket == Some(true) {
        overlay["providers"]["openaiResponsesWebsockets"] = true.into();
    }
    if plan.option("role_web").is_none()
        && plan.profile.web_search == Some(true)
        && matches!(
            plan.profile.protocol,
            Some(ProviderType::Responses | ProviderType::Gemini)
        )
    {
        roles["web"] = "web/hosted".into();
        overlay["retry"]["fallbackChains"]["web"] = json!([]);
    }
    if plan.profile.image_generation == Some(true)
        && let Some(image) = plan.catalog.images.first()
    {
        roles["image"] = format!("{id}/{image}").into();
        overlay["generate_image"]["enabled"] = true.into();
        overlay["retry"]["fallbackChains"]["image"] = json!([]);
    }
    if roles.as_object().is_some_and(|o| !o.is_empty()) {
        overlay["modelRoles"] = roles;
    }
    if overlay.as_object().is_some_and(|o| !o.is_empty()) {
        let path = files::private("omp-roles.yml")?;
        plan.launch
            .args
            .extend(["--config".into(), path.display().to_string()]);
        plan.json(&path, &overlay)?;
    }
    Ok(())
}
