use super::{Client, ClientKind, ClientMode, Error, Format, Plan, catalog::levels, files, invalid};
use monoize_core::config::ProviderType;
use serde_json::{Value, json};
use yaml_edit::{Document, Mapping};

pub(super) const CLIENT: Client = Client {
    kind: ClientKind::Dsh,
    name: "DeepSeek Harness",
    bin: "dsh",
    desktop: Some("DeepSeek Harness"),
    ide: None,
    modes: &[ClientMode::Launch, ClientMode::Beside],
    options: &["model", "reasoning", "profile", "title"],
    configure,
};
const EXTENSION: &str = "llm-pi-ai";

fn provider(plan: &Plan<'_>, key: &str) -> Value {
    let (api, suffix) = match plan.profile.protocol {
        Some(ProviderType::Messages) => ("anthropic-messages", ""),
        Some(ProviderType::Gemini) => ("google-generative-ai", "/v1beta"),
        Some(ProviderType::ChatCompletion) => ("openai-completions", "/v1"),
        _ => ("openai-responses", "/v1"),
    };
    let mut model = json!({"id":plan.model});
    if plan.profile.image_input == Some(true) {
        model["input"] = json!(["text", "image"]);
    }
    for level in levels(plan.profile) {
        model["reasoningEfforts"][&level] = json!(level);
    }
    let mut provider = json!({"apiKeyEnv":key,"baseURL":format!("{}{suffix}",plan.base),"api":api,"models":[model]});
    if let Some(level) = plan.option("reasoning") {
        provider["reasoning"] = level.into();
    }
    provider
}

fn configure(plan: &mut Plan<'_>) -> Result<(), Error> {
    let home = files::directory("DSH_HOME", ".dsh")?;
    let profile = plan.option("profile").unwrap_or("headless");
    let config = home.join("profiles").join(profile).join("cordis.patch.yml");
    let user = plan.target(&config, Format::Cordis)?;
    let global = plan.target(&home.join("cordis.patch.yml"), Format::Cordis)?;
    let refs = plan.target(&home.join(".credentials.yaml"), Format::Yaml)?;
    let env = plan.target(&home.join(".env"), Format::Dotenv)?;
    let id = plan.free(|name| {
        let key = variable(name);
        user.data.get(name).is_some()
            || global.data.get(name).is_some()
            || refs.data["refs"].get(&key).is_some()
            || env.data.get(&key).is_some()
            || std::env::var_os(&key).is_some()
    });
    let key = variable(&id);
    let path = files::private("dsh.yml")?;
    plan.launch.args = vec![
        if profile == "web" { "web" } else { "headless" }.into(),
        "--patch".into(),
        path.display().to_string(),
    ];
    plan.launch.env.insert(key.clone(), plan.token.clone());
    let run = patch(plan, &id, &key, &user.data, &global.data);
    let summary = run
        .iter()
        .map(|row| format!("+ {}\n", row["id"].as_str().unwrap()))
        .collect();
    plan.add_generated(
        plan.target(&path, Format::Private)?,
        serde_json::to_string_pretty(&run).unwrap(),
        summary,
    )?;
    if plan.settings.mode == ClientMode::Beside {
        if !global.data.as_object().unwrap().is_empty() {
            return Err(invalid(
                "The global dsh patch overrides this profile's providers. Use Launch instead.",
            ));
        }
        if plan.option("profile").is_none_or(|p| p == "headless") {
            plan.add(env, json!({(&key):plan.token}))?;
        } else {
            plan.add(refs, json!({"version":1,"refs":{(&key):plan.token}}))?;
        }
        plan.add(user, json!({(id):provider(plan,&key)}))?;
    }
    Ok(())
}

fn variable(id: &str) -> String {
    format!("{}_DSH_SECRET", id.replace('-', "_").to_ascii_uppercase())
}

fn patch(plan: &Plan<'_>, id: &str, key: &str, profile: &Value, global: &Value) -> Vec<Value> {
    let native = plan.profile.canonical.starts_with("deepseek-");
    let mut run = vec![];
    if native {
        run.push(json!({"id":"llm-deepseek","config":{"baseURL":plan.base,"apiKeyEnv":key}}));
        if plan.profile.web_search == Some(true) {
            run.push(json!({"id":"web-search-deepseek","config":{"baseURL":format!("{}/v1",plan.base),"apiKeyEnv":key}}));
        }
    } else {
        let mut providers = if global.as_object().unwrap().is_empty() {
            profile.clone()
        } else {
            global.clone()
        };
        providers[id] = provider(plan, key);
        run.push(json!({"id":EXTENSION,"config":{"providers":providers}}));
    }
    let mut selection =
        json!({"provider":if native{"deepseek-official"}else{id},"model":plan.model});
    if let Some(level) = plan.option("reasoning") {
        selection["reasoningEffort"] = level.into();
    }
    run.push(json!({"id":"agent-default-model","config":selection}));
    if plan.option("title") == Some("primary") {
        run.push(json!({"id":"auxiliary-model-session-title","config":{"model":"primary"}}));
    }
    run
}

fn document(text: &str) -> Result<Document, Error> {
    text.parse()
        .map_err(|_| invalid("Fix the YAML in the dsh profile before continuing."))
}

fn as_value(node: &yaml_edit::YamlNode) -> Value {
    if let Some(map) = node.as_mapping() {
        let mut out = json!({});
        for key in map
            .keys()
            .filter_map(|k| k.as_scalar().map(|s| s.as_string()))
        {
            if let Some(n) = map.get(key.as_str()) {
                out[key] = as_value(&n);
            }
        }
        return out;
    }
    if let Some(seq) = node.as_sequence() {
        return Value::Array(seq.values().map(|n| as_value(&n)).collect());
    }
    let text = node.to_string();
    serde_json::from_str(&text).unwrap_or_else(|_| {
        node.as_scalar()
            .map(|s| s.as_string())
            .unwrap_or(text)
            .into()
    })
}

fn section(doc: &Document) -> Option<(usize, Mapping)> {
    doc.as_sequence()?
        .values()
        .enumerate()
        .filter_map(|(index, item)| {
            let map = item.as_mapping()?;
            (map.get("id")?.as_scalar()?.as_string() == EXTENSION).then(|| (index, map.clone()))
        })
        .last()
}

pub(super) fn providers(text: &str) -> Result<Value, Error> {
    let doc = document(text)?;
    let Some((_, section)) = section(&doc) else {
        return Ok(json!({}));
    };
    Ok(section
        .get_mapping("config")
        .and_then(|c| c.get("providers"))
        .map(|v| as_value(&v))
        .unwrap_or_else(|| json!({})))
}

pub(super) fn cordis(text: &str, updates: &Value) -> Result<String, Error> {
    let doc = document(text)?;
    let Some((index, section)) = section(&doc) else {
        if !text
            .lines()
            .all(|l| l.trim().is_empty() || l.trim_start().starts_with('#'))
            && doc.as_sequence().is_none()
        {
            return Err(invalid("Use a YAML sequence for the dsh profile."));
        }
        let item = json!({"id":EXTENSION,"config":{"providers":updates}});
        if text.trim_start().starts_with('[') {
            let seq = doc.as_sequence().unwrap();
            seq.push(document(&item.to_string())?.as_mapping().unwrap());
            return Ok(doc.to_string());
        }
        let newline = if text.is_empty() || text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        return Ok(format!("{text}{newline}- {item}\n"));
    };
    if !section.contains_key("config") {
        section.set("config", Mapping::new());
    }
    let cfg = section
        .get_mapping("config")
        .ok_or_else(|| invalid("dsh requires a config mapping."))?;
    if !cfg.contains_key("providers") {
        cfg.set("providers", Mapping::new());
    }
    let providers = cfg
        .get_mapping("providers")
        .ok_or_else(|| invalid("dsh requires a providers mapping."))?;
    for (name, value) in updates.as_object().unwrap() {
        if value.is_null() {
            providers.remove(name.as_str());
        } else {
            providers.set(
                name.as_str(),
                document(&value.to_string())?
                    .as_mapping()
                    .ok_or_else(|| invalid("Expected a provider mapping."))?,
            );
        }
    }
    if providers.is_empty() {
        cfg.remove("providers");
    }
    if cfg.is_empty() {
        section.remove("config");
    }
    if section.len() == 1 {
        doc.as_sequence().unwrap().remove(index);
    }
    Ok(doc.to_string())
}

pub(super) fn dotenv(text: &str, patch: &Value) -> String {
    let values = patch.as_object().unwrap();
    let mut result = String::new();
    for line in text.split_inclusive('\n') {
        if !line
            .split_once('=')
            .is_some_and(|(key, _)| values.contains_key(key.trim()))
        {
            result.push_str(line);
        }
    }
    for (name, value) in values {
        if let Some(value) = value.as_str() {
            if !result.is_empty() && !result.ends_with('\n') {
                result.push('\n');
            }
            result.push_str(&format!("{name}={value}\n"));
        }
    }
    result
}
