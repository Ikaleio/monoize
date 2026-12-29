//! Both Pi variants load user extensions before applying `--model`.
use super::{ClientMode, Error, Format, ModelProfile, Plan, catalog::levels, files};
use monoize_core::config::ProviderType;
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn model(id: &str, profile: &ModelProfile, base: &str) -> Value {
    let mut value = json!({"id":id,"name":id});
    let (api, suffix) = match profile.protocol {
        Some(ProviderType::Messages) => ("anthropic-messages", ""),
        Some(ProviderType::Gemini) => ("google-generative-ai", "/v1beta"),
        Some(ProviderType::ChatCompletion) => ("openai-completions", "/v1"),
        _ => ("openai-responses", "/v1"),
    };
    value["api"] = api.into();
    if suffix != "/v1" {
        value["baseUrl"] = format!("{base}{suffix}").into();
    }
    if let Some(window) = profile.context_window {
        value["contextWindow"] = window.into();
    }
    if let Some(output) = profile.output_limit {
        value["maxTokens"] = output.into();
    }
    value["input"] = if profile.image_input == Some(true) {
        json!(["text", "image"])
    } else {
        json!(["text"])
    };
    if profile.reasoning_levels.is_some() {
        value["reasoning"] = (!levels(profile).is_empty()).into();
    }
    value
}

pub(super) fn register(
    plan: &mut Plan<'_>,
    home: &Path,
    id: &str,
    provider: Value,
    name: &str,
    body: &str,
) -> Result<(), Error> {
    let source = files::private(&format!("{name}.json"))?;
    let extension = if plan.settings.mode == ClientMode::Launch {
        let path = files::private(&format!("{name}.ts"))?;
        plan.launch
            .args
            .extend(["-e".into(), path.display().to_string()]);
        path
    } else {
        home.join("extensions").join(format!("{id}.ts"))
    };
    let selector = match plan.option("thinking") {
        Some(level) => format!("{id}/{}:{level}", plan.model),
        None => format!("{id}/{}", plan.model),
    };
    plan.launch.args.extend(["--model".into(), selector]);
    // Resolve credentials only at startup. A missing private file is harmless
    // when a user removed Lite without running its uninstaller.
    let script = format!(
        "import {{existsSync,readFileSync}} from 'node:fs';\nconst file = {};\nconst id = {id:?};\n{body}\n",
        json!(source)
    );
    plan.add(plan.target(&source, Format::Json)?, provider)?;
    plan.add(plan.target(&extension, Format::Private)?, script.into())
}
