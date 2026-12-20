use super::*;
use std::collections::{BTreeMap, BTreeSet};

impl ModelRegistryStore {
    /// Fetch models.dev and upsert metadata rows (MP-Y10). Metadata rows no
    /// longer carry prices; `model_prices` is written only by the price sync
    /// engine (`price_sync`).
    pub async fn sync_from_models_dev(
        &self,
        http: &reqwest::Client,
    ) -> Result<ModelMetadataSyncResult, String> {
        self.db()?;
        let root = crate::price_sync::fetch_models_dev_root(http).await?;
        self.apply_models_dev_metadata(&root).await
    }

    /// Apply one parsed models.dev snapshot to `model_metadata_records`:
    /// delete non-manual rows, then insert one row per canonical model that
    /// appears in the v2 catalog, including unpriced models. Manual rows are kept and
    /// counted as skipped.
    pub async fn apply_models_dev_metadata(
        &self,
        root: &Value,
    ) -> Result<ModelMetadataSyncResult, String> {
        let grouped = group_models_dev_variants(root)?;
        let guard = self.db()?.write().await;
        let txn = guard.begin().await.map_err(|e| e.to_string())?;
        let result = self.sync_metadata_tx(&txn, &grouped).await?;
        txn.commit().await.map_err(|e| e.to_string())?;
        Ok(result)
    }

    pub(crate) async fn sync_metadata_tx(
        &self,
        txn: &sea_orm::DatabaseTransaction,
        grouped: &[(String, Vec<SyncProviderVariant>)],
    ) -> Result<ModelMetadataSyncResult, String> {
        let db = self.db()?;
        let fetched_at = crate::timestamps::rfc3339(Timestamp::now());

        let del_result = txn
            .execute_raw(db.stmt(
                "DELETE FROM model_metadata_records WHERE source != 'manual'",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let deleted = del_result.rows_affected();

        let manual_rows = txn
            .query_all_raw(db.stmt(
                "SELECT model_id FROM model_metadata_records WHERE source = 'manual'",
                vec![],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let manual_ids = manual_rows
            .into_iter()
            .map(|row| {
                row.try_get::<String>("", "model_id")
                    .map_err(|e| e.to_string())
            })
            .collect::<Result<std::collections::HashSet<_>, _>>()?;

        let (metadata_writes, skipped) = prepare_metadata_writes(grouped, &manual_ids);
        self.write_models_dev_metadata(txn, &metadata_writes, &fetched_at)
            .await?;

        let upserted = metadata_writes.len();
        Ok(ModelMetadataSyncResult {
            success: true,
            upserted,
            skipped,
            deleted,
            fetched_at,
        })
    }

    async fn write_models_dev_metadata(
        &self,
        txn: &sea_orm::DatabaseTransaction,
        metadata_writes: &[ModelsDevMetadataWrite],
        fetched_at: &str,
    ) -> Result<(), String> {
        const METADATA_SYNC_CHUNK_SIZE: usize = 100;
        let db = self.db()?;
        for chunk in metadata_writes.chunks(METADATA_SYNC_CHUNK_SIZE) {
            let mut values: Vec<sea_orm::Value> = Vec::with_capacity(chunk.len() * 8);
            let mut rows = Vec::with_capacity(chunk.len());
            for row in chunk {
                let start = values.len() + 1;
                values.extend([
                    row.model_name.clone().into(),
                    row.provider_id.clone().into(),
                    row.mode.clone().into(),
                    row.max_input_tokens.into(),
                    row.max_output_tokens.into(),
                    row.max_tokens.into(),
                    row.raw_json.clone().into(),
                    fetched_at.to_string().into(),
                ]);
                let mut placeholders = (start..start + 7)
                    .map(|index| format!("${index}"))
                    .collect::<Vec<_>>();
                placeholders.push("'models_dev'".to_string());
                placeholders.push(format!("${}", start + 7));
                // Placeholder order: 7 data columns, literal source, updated_at.
                rows.push(format!("({})", placeholders.join(", ")));
            }
            txn.execute_raw(db.stmt(
                &format!(
                    "INSERT INTO model_metadata_records
                     (model_id, models_dev_provider, mode, max_input_tokens,
                      max_output_tokens, max_tokens, raw_json, source, updated_at)
                     VALUES {}
                     ON CONFLICT(model_id) DO UPDATE SET
                       models_dev_provider=excluded.models_dev_provider,
                       mode=excluded.mode,
                       max_input_tokens=excluded.max_input_tokens,
                       max_output_tokens=excluded.max_output_tokens,
                       max_tokens=excluded.max_tokens,
                       raw_json=excluded.raw_json,
                       source=excluded.source,
                       updated_at=excluded.updated_at",
                    rows.join(", ")
                ),
                values,
            ))
            .await
            .map_err(|e| e.to_string())?;
        }

        Ok(())
    }
}

fn prepare_metadata_writes(
    grouped: &[(String, Vec<SyncProviderVariant>)],
    manual_ids: &std::collections::HashSet<String>,
) -> (Vec<ModelsDevMetadataWrite>, usize) {
    let mut metadata_writes = Vec::new();
    let mut skipped = 0usize;
    for (model_name, variants) in grouped {
        if manual_ids.contains(model_name) {
            skipped += 1;
            continue;
        }

        let winner = official_variant(variants).unwrap_or(&variants[0]);
        let mode = winner.raw["type"].as_str().unwrap_or("chat");

        let mut providers_map = serde_json::Map::new();
        for v in variants {
            providers_map.insert(v.provider_id.clone(), v.raw.clone());
        }
        metadata_writes.push(ModelsDevMetadataWrite {
            model_name: model_name.clone(),
            provider_id: winner.provider_id.clone(),
            mode: mode.to_string(),
            max_input_tokens: winner.max_input_tokens,
            max_output_tokens: winner.max_output_tokens,
            max_tokens: winner.max_tokens,
            raw_json: serde_json::json!({ "providers": providers_map }).to_string(),
        });
    }

    (metadata_writes, skipped)
}

#[derive(Clone)]
pub(crate) struct SyncProviderVariant {
    pub(crate) provider_id: String,
    pub(crate) official: bool,
    pub(crate) max_input_tokens: Option<i64>,
    pub(crate) max_output_tokens: Option<i64>,
    pub(crate) max_tokens: Option<i64>,
    pub(crate) raw: Value,
}

struct ModelsDevMetadataWrite {
    model_name: String,
    provider_id: String,
    mode: String,
    max_input_tokens: Option<i64>,
    max_output_tokens: Option<i64>,
    max_tokens: Option<i64>,
    raw_json: String,
}

/// Bind provider aliases only through an unambiguous lab/model identity.
/// A reseller's rate is never used to price the corresponding lab model.
pub(crate) fn group_models_dev_variants(
    root: &Value,
) -> Result<Vec<(String, Vec<SyncProviderVariant>)>, String> {
    let providers = root
        .as_object()
        .ok_or("parse_failed: expected v2 providers")?;
    let mut grouped: BTreeMap<String, Vec<SyncProviderVariant>> = BTreeMap::new();
    let mut identities: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut official: BTreeMap<String, Vec<SyncProviderVariant>> = BTreeMap::new();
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
            let mut raw = model.clone();
            if let Some(cost) = raw.get_mut("cost") {
                crate::catalog_pricing::stringify_prices(cost);
            }
            let limit = &model["limit"];
            let v = SyncProviderVariant {
                provider_id: provider.clone(),
                official: is_official,
                max_input_tokens: limit.get("input").and_then(value_to_i64),
                max_output_tokens: limit.get("output").and_then(value_to_i64),
                max_tokens: limit.get("context").and_then(value_to_i64),
                raw,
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
        if sources.iter().all(|v| v.raw["cost"] == first.raw["cost"]) {
            grouped.entry(id).or_default().push(first.clone());
        }
    }
    Ok(grouped.into_iter().collect())
}

pub(crate) fn official_variant(variants: &[SyncProviderVariant]) -> Option<&SyncProviderVariant> {
    let mut eligible = variants.iter().filter(|v| v.official);
    let first = eligible.next()?;
    eligible
        .all(|v| v.raw["cost"] == first.raw["cost"])
        .then_some(first)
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
pub(crate) fn official_provider_for_model(model_id: &str) -> Option<&'static str> {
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

pub(crate) fn should_ignore_sync_model(model_id: &str) -> bool {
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
