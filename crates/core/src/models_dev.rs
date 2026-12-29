//! Shared model identities, limits, and variant selection for the models.dev v2 document.

use crate::monoize_routing::ModelTokenLimits;
use crate::urp::Effort;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const URL: &str = "https://models.dev/experimental/v2.0/api.json";

/// Reject a partial upstream snapshot before it replaces a usable one.
pub fn validate(root: &Value) -> Result<(), String> {
    for provider in ["openai", "anthropic", "google", "deepseek"] {
        if !root[provider]["models"]
            .as_object()
            .is_some_and(|models| !models.is_empty())
        {
            return Err(format!(
                "parse_failed: incomplete v2 catalog, missing {provider}"
            ));
        }
    }
    Ok(())
}

pub type Groups<T> = Vec<(String, Vec<Variant<T>>)>;

/// Only the fields used by local clients. No pricing, descriptions or provider configuration.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hints {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<i64>,
    /// End of the first context band. Never retain a rate or an account-specific condition.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<Effort>>,
}

/// End of the first context band in models.dev text input overrides. This does not
/// depend on the prices themselves or retain account-specific conditions.
pub fn context_band(overrides: &Value) -> Option<i64> {
    overrides
        .as_array()?
        .iter()
        .filter_map(|tier| {
            let condition = &tier["when"]["context"];
            condition["gt"]
                .as_i64()
                .or_else(|| condition["gte"].as_i64()?.checked_sub(1))
        })
        .filter(|&n| n > 0)
        .min()
}

impl Hints {
    fn of(model: &Value, limits: &ModelTokenLimits) -> Self {
        let image = model["modalities"]["input"].as_array().map(|input| {
            input
                .iter()
                .filter_map(Value::as_str)
                .any(|s| s == "image" || s.starts_with("image/"))
        });
        let reasoning = &model["capabilities"]["reasoning"];
        let efforts = reasoning["supported"].as_bool().map(|supported| {
            let mut levels = Vec::new();
            if supported && let Some(raw) = reasoning["effort"].as_array() {
                for value in raw.iter().filter_map(Value::as_str) {
                    if !value.is_empty()
                        && value != "default"
                        && !levels.iter().any(|e: &Effort| e.as_str() == value)
                    {
                        levels.push(Effort::from(value.to_owned()));
                    }
                }
            }
            levels
        });
        Self {
            working: context_band(&model["cost"]["text"]["input"]["overrides"]),
            context: limits.max_tokens.filter(|&n| n > 0),
            input: limits.max_input_tokens.filter(|&n| n > 0),
            output: limits.max_output_tokens.filter(|&n| n > 0),
            image,
            efforts,
        }
    }
}

/// Index both verbatim provider IDs and the same normalized aliases used by the server.
#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Catalog(BTreeMap<String, Hints>);

impl Catalog {
    pub fn parse(root: &Value) -> Result<Self, String> {
        validate(root)?;
        let project = |model: &Value, limits: &ModelTokenLimits| {
            (
                model["id"].as_str().unwrap().to_owned(),
                Hints::of(model, limits),
            )
        };
        let agree = |a: &(String, Hints), b: &(String, Hints)| a.1 == b.1;
        let mut exact = BTreeMap::new();
        let mut aliases = BTreeMap::new();
        for (id, variants) in group(root, project, agree)? {
            let primary = official_variant(&variants, agree).unwrap_or(&variants[0]);
            aliases.insert(id, primary.raw.1.clone());
            for variant in variants {
                let (id, facts) = variant.raw;
                if variant.official {
                    exact.insert(id, facts);
                } else {
                    exact.entry(id).or_insert(facts);
                }
            }
        }
        aliases.append(&mut exact);
        Ok(Self(aliases))
    }

    pub fn lookup(&self, id: &str) -> Option<&Hints> {
        self.0
            .get(id)
            .or_else(|| self.0.get(&normalize_model_id(id, None)))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Limits and the caller's projection of one provider's entry.
#[derive(Clone)]
pub struct Variant<T> {
    pub provider_id: String,
    pub official: bool,
    pub max_input_tokens: Option<i64>,
    pub max_output_tokens: Option<i64>,
    pub max_tokens: Option<i64>,
    pub raw: T,
}

/// Bind provider aliases only through an unambiguous lab/model identity.
/// The caller decides which metadata to keep and when official variants agree.
pub fn group<T: Clone>(
    root: &Value,
    project: impl Fn(&Value, &ModelTokenLimits) -> T,
    agree: impl Fn(&T, &T) -> bool,
) -> Result<Groups<T>, String> {
    let providers = root
        .as_object()
        .ok_or("parse_failed: expected v2 providers")?;
    let mut grouped: BTreeMap<String, Vec<Variant<T>>> = BTreeMap::new();
    let mut identities: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut official: BTreeMap<String, Vec<Variant<T>>> = BTreeMap::new();
    for (provider, data) in providers {
        let models = data["models"]
            .as_object()
            .ok_or_else(|| format!("parse_failed: missing {provider}.models"))?;
        for (name, model) in models {
            let id = normalize_model_id(name, Some(provider));
            if id.is_empty() || should_ignore_sync_model(&id) {
                continue;
            }
            if model["id"].as_str() != Some(name) || !model["type"].is_string() {
                return Err(format!("parse_failed: invalid v2 model {provider}/{name}"));
            }
            // Workers AI also hosts third-party models. Only Cloudflare's own
            // namespace supplies the missing lab identity for Clef.
            let cloudflare_id = (provider == "cloudflare-workers-ai")
                .then(|| name.strip_prefix("@cf/cloudflare/"))
                .flatten()
                .map(|slug| format!("cloudflare/{slug}"));
            let lab_id = model["canonical_id"].as_str().or(cloudflare_id.as_deref());
            let is_official = match lab_id.and_then(|s| s.split_once('/')) {
                Some((lab, _)) => {
                    provider == lab
                        || matches!(
                            (lab, provider.as_str()),
                            ("cloudflare", "cloudflare-workers-ai")
                                | ("amazon", "amazon-bedrock")
                                | ("microsoft", "azure")
                                | ("tencent", "tencent-tokenhub")
                                | ("bytedance-seed", "volcengine")
                        )
                }
                None => official_provider_for_model(&id) == Some(provider.as_str()),
            };
            let limit = &model["limit"];
            let limits = ModelTokenLimits {
                max_input_tokens: limit.get("input").and_then(value_to_i64),
                max_output_tokens: limit.get("output").and_then(value_to_i64),
                max_tokens: limit.get("context").and_then(value_to_i64),
                context_band: None,
            };
            let v = Variant {
                provider_id: provider.clone(),
                official: is_official,
                max_input_tokens: limits.max_input_tokens,
                max_output_tokens: limits.max_output_tokens,
                max_tokens: limits.max_tokens,
                raw: project(model, &limits),
            };
            let identity = lab_id
                .map(str::to_lowercase)
                .unwrap_or_else(|| format!("{provider}/{id}"));
            if is_official {
                let canonical = normalize_model_id(&identity, Some(provider));
                identities
                    .entry(canonical)
                    .or_default()
                    .insert(identity.clone());
                official
                    .entry(identity.clone())
                    .or_default()
                    .push(v.clone());
            }
            if is_official || lab_id.is_some() {
                identities.entry(id.clone()).or_default().insert(identity);
            }
            grouped.entry(id).or_default().push(v);
        }
    }
    if official.is_empty() {
        return Err("parse_failed: no first-party v2 models".into());
    }
    for (id, keys) in identities {
        if keys.len() != 1
            || grouped
                .get(&id)
                .is_some_and(|v| v.iter().any(|x| x.official))
        {
            continue;
        }
        let Some(sources) = keys.first().and_then(|k| official.get(k)) else {
            continue;
        };
        let first = &sources[0];
        if sources.iter().all(|v| agree(&v.raw, &first.raw)) {
            grouped.entry(id).or_default().push(first.clone());
        }
    }
    Ok(grouped.into_iter().collect())
}

/// Take an official entry only when every official source agrees.
pub fn official_variant<T>(
    variants: &[Variant<T>],
    agree: impl Fn(&T, &T) -> bool,
) -> Option<&Variant<T>> {
    let mut eligible = variants.iter().filter(|v| v.official);
    let first = eligible.next()?;
    eligible.all(|v| agree(&v.raw, &first.raw)).then_some(first)
}

/// MP-Y8 official family→provider table: a case-insensitive prefix test on
/// the canonical model id, first matching row wins. `o<digit>` is the letter
/// `o` followed by an ASCII digit.
const OFFICIAL_FAMILY_PROVIDERS: &[(&str, &str)] = &[
    ("gpt-", "openai"),
    ("text-embedding-", "openai"),
    ("voxtral-", "mistral"),
    ("wan", "alibaba"),
    ("chatgpt-", "openai"),
    ("claude-", "anthropic"),
    ("gemini-", "google"),
    ("gemma-", "google"),
    ("grok-", "xai"),
    ("deepseek-", "deepseek"),
    ("mistral-", "mistral"),
    ("codestral-", "mistral"),
    ("pixtral-", "mistral"),
    ("ministral-", "mistral"),
    ("magistral-", "mistral"),
    ("devstral-", "mistral"),
    ("qwen", "alibaba"),
    ("qwq-", "alibaba"),
    ("qvq-", "alibaba"),
    ("llama-", "meta"),
    ("command-", "cohere"),
    ("kimi-", "moonshotai"),
    ("moonshot-", "moonshotai"),
    ("glm-", "zhipuai"),
    ("minimax-", "minimax"),
    ("step-", "stepfun"),
    ("sonar", "perplexity"),
    ("solar-", "upstage"),
    ("phi-", "azure"),
    ("mimo-", "xiaomi"),
    ("mercury", "inception"),
];

/// Maps a canonical (bare, lowercase) model ID to its official provider ID on
/// models.dev per MP-Y8. Returns `None` for unrecognized families.
fn official_provider_for_model(model_id: &str) -> Option<&'static str> {
    let lower = model_id.to_ascii_lowercase();
    // OpenAI o-series: "o" followed by a digit (o1, o3-pro, o4-mini, etc.)
    if lower.starts_with('o') && lower.as_bytes().get(1).is_some_and(|b| b.is_ascii_digit()) {
        return Some("openai");
    }
    OFFICIAL_FAMILY_PROVIDERS
        .iter()
        .find(|(prefix, _)| lower.starts_with(prefix))
        .map(|(_, provider)| *provider)
}

fn should_ignore_sync_model(model_id: &str) -> bool {
    model_id == "auto"
        || model_id.ends_with("-thinking")
        || model_id.ends_with(":thinking")
        || model_id.ends_with("-think")
}

fn value_to_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|v| i64::try_from(v).ok()))
}

const KNOWN_PROVIDER_PREFIXES: &[&str] = &[
    "openai",
    "anthropic",
    "google",
    "xai",
    "mistral",
    "deepseek",
    "cohere",
    "meta",
    "minimax",
    "perplexity",
    "stepfun",
    "zhipuai",
    "nvidia",
    "moonshotai",
    "alibaba",
    "amazon-bedrock",
    "vercel",
    "openrouter",
    "azure",
    "groq",
    "fireworks",
    "together",
    "cloudflare",
    "replicate",
];

fn strip_provider_prefix_once<'a>(segment: &'a str, provider: &str) -> Option<&'a str> {
    segment
        .strip_prefix(&format!("{provider}--"))
        .or_else(|| segment.strip_prefix(&format!("{provider}.")))
}

fn is_known_provider_prefix(prefix: &str) -> bool {
    KNOWN_PROVIDER_PREFIXES.contains(&prefix)
}

/// Strip the catalog path and known provider-name decorations.
pub fn normalize_model_id(raw: &str, provider_hint: Option<&str>) -> String {
    let mut segment = raw.rsplit('/').next().unwrap_or(raw).to_ascii_lowercase();

    if let Some(hint) = provider_hint {
        let hint = hint.to_ascii_lowercase();
        if let Some(rest) = strip_provider_prefix_once(&segment, &hint) {
            segment = rest.to_string();
        }
    }

    if let Some((prefix, _)) = segment.split_once("--")
        && is_known_provider_prefix(prefix)
        && let Some(rest) = strip_provider_prefix_once(&segment, prefix)
    {
        segment = rest.to_string();
    }

    if let Some((prefix, _)) = segment.split_once('.')
        && is_known_provider_prefix(prefix)
        && let Some(rest) = strip_provider_prefix_once(&segment, prefix)
    {
        segment = rest.to_string();
    }

    segment
}
