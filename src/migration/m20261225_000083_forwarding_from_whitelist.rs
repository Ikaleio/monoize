use sea_orm::{ConnectionTrait, Statement, TransactionTrait};
use sea_orm_migration::prelude::*;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(DeriveMigrationName)]
pub struct Migration;

// `forwarding` replaced the whitelists of a provider and of the settings, and started empty. This
// carries over what they said. An entry without a counterpart goes to the log, because nothing else
// tells an operator that it stopped working.
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let backend = manager.get_database_backend();
        let tx = manager.get_connection().begin().await?;
        let query = |sql: &str| tx.query_all_raw(Statement::from_string(backend, sql));

        let mut settings = HashMap::new();
        for row in query("SELECT key, value FROM system_settings").await? {
            settings.insert(
                row.try_get::<String>("", "key")?,
                row.try_get::<String>("", "value")?,
            );
        }
        // The old settings treated a broken value like an absent one.
        let shared: HashMap<String, Vec<String>> = settings
            .get("monoize_extra_fields_whitelist")
            .and_then(|value| serde_json::from_str(value).ok())
            .unwrap_or_default();
        let shares_nested = settings
            .get("monoize_strip_cross_protocol_nested_extra")
            .is_some_and(|value| value == "false");

        let mut types: HashMap<String, BTreeSet<String>> = HashMap::new();
        let channels = "SELECT provider_id, provider_type, model_overrides_json \
                        FROM monoize_channels";
        for row in query(channels).await? {
            let overrides: Vec<Value> = parse(&row.try_get::<String>("", "model_overrides_json")?)?;
            let of_models = overrides
                .iter()
                .filter_map(|entry| entry["api_type"].as_str().map(str::to_owned));
            let types = types.entry(row.try_get("", "provider_id")?).or_default();
            types.insert(row.try_get("", "provider_type")?);
            types.extend(of_models);
        }

        // A nightly build could already set `forwarding`.
        let providers = "SELECT id, name, extra_fields_whitelist, strip_cross_protocol_nested_extra \
                         FROM monoize_providers WHERE forwarding = '{}' ORDER BY id";
        for row in query(providers).await? {
            let id: String = row.try_get("", "id")?;
            let name: String = row.try_get("", "name")?;
            let own: Option<String> = row.try_get("", "extra_fields_whitelist")?;
            let own: Vec<String> = own.as_deref().map(parse).transpose()?.unwrap_or_default();
            let strips: Option<i32> = row.try_get("", "strip_cross_protocol_nested_extra")?;
            if strips.map_or(shares_nested, |strips| strips == 0) {
                tracing::warn!(
                    provider = name,
                    "strip_cross_protocol_nested_extra = false is gone: a request that changes its \
                     protocol carries only the fields that Monoize knows"
                );
            }
            let mut carried = Carried::default();
            // Without a channel yet, the entries hold for whichever type comes.
            let types = types.remove(&id);
            for api_type in types.unwrap_or_else(|| BTreeSet::from([String::new()])) {
                let entries = shared.get(&api_type).into_iter().flatten().chain(&own);
                carried.read(&api_type, entries.map(String::as_str));
            }
            let (forwarding, left) = carried.finish();
            if !left.is_empty() {
                tracing::warn!(
                    provider = name,
                    entries = ?left,
                    "these whitelist entries have no counterpart in `forwarding`: it takes no \
                     wildcards, and a `field_remove` transform is what removes a field that \
                     Monoize knows"
                );
            }
            if forwarding.is_empty() {
                continue;
            }
            let forwarding = Value::Object(forwarding).to_string();
            tracing::info!(
                provider = name,
                forwarding,
                "carried the field whitelist over"
            );
            tx.execute_raw(Statement::from_sql_and_values(
                backend,
                "UPDATE monoize_providers SET forwarding = $1 WHERE id = $2",
                [forwarding.into(), id.into()],
            ))
            .await?;
        }
        tx.commit().await
    }

    /// The whitelists are still there.
    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

fn parse<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, DbErr> {
    serde_json::from_str(raw).map_err(|error| DbErr::Custom(error.to_string()))
}

/// Members that let another model answer, which `forwarding.fallback` decides about.
const SWITCHES_MODEL: [&str; 2] = ["fallbacks", "models"];

/// Members that Monoize reads into fields of its own. `forwarding` has no say about them: they go
/// out whenever the upstream has a place for them.
fn known_members(api_type: &str) -> &'static [&'static str] {
    match api_type {
        "chat_completion" => &[
            "audio",
            "cache_control",
            "chat_template_kwargs",
            "enable_thinking",
            "frequency_penalty",
            "function_call",
            "functions",
            "image_config",
            "include_reasoning",
            "logprobs",
            "max_completion_tokens",
            "max_tokens",
            "metadata",
            "modalities",
            "n",
            "parallel_tool_calls",
            "presence_penalty",
            "prompt_cache_key",
            "prompt_cache_options",
            "prompt_cache_retention",
            "random_seed",
            "reasoning",
            "reasoning_effort",
            "response_format",
            "safety_identifier",
            "seed",
            "service_tier",
            "session_id",
            "stop",
            "store",
            "stream_options",
            "temperature",
            "thinking",
            "thinking_budget",
            "top_k",
            "top_logprobs",
            "top_p",
            "user",
            "user_id",
            "verbosity",
            "web_search_options",
        ],
        "responses" => &[
            "background",
            "context_management",
            "include",
            "metadata",
            "parallel_tool_calls",
            "prompt",
            "prompt_cache_key",
            "prompt_cache_options",
            "prompt_cache_retention",
            "safety_identifier",
            "service_tier",
            "store",
            "text",
            "top_logprobs",
            "user",
        ],
        "messages" => &[
            "cache_control",
            "inference_geo",
            "max_tokens",
            "metadata",
            "output_config",
            "service_tier",
            "speed",
            "stop_sequences",
            "thinking",
            "top_k",
        ],
        "gemini" => &[
            "cachedContent",
            "continuationToken",
            "generationConfig",
            "serviceTier",
            "service_tier",
            "store",
            "toolConfig",
        ],
        "openai_image" | "openrouter_image" => &[
            "aspect_ratio",
            "background",
            "complexity",
            "frame_count",
            "frame_duration_ms",
            "input_fidelity",
            "moderation",
            "n",
            "output_compression",
            "output_format",
            "partial_images",
            "quality",
            "resolution",
            "response_format",
            "safety_identifier",
            "seed",
            "size",
            "style",
            "svg",
            "user",
        ],
        _ => &[],
    }
}

/// What the whitelists of one provider become.
#[derive(Default)]
struct Carried {
    allowed: BTreeSet<String>,
    blocked: BTreeSet<String>,
    fallback: bool,
    /// Entries as the operator wrote them.
    left: BTreeSet<String>,
}

impl Carried {
    /// Reads the entries for the channels of one type. For each member the last entry counted.
    fn read<'a>(&mut self, api_type: &str, entries: impl DoubleEndedIterator<Item = &'a str>) {
        let known = known_members(api_type);
        let mut seen = HashSet::new();
        for entry in entries.rev().map(str::trim) {
            let (member, is_allowed) = match entry.strip_prefix('!') {
                Some(member) => (member.trim(), false),
                None => (entry, true),
            };
            if !seen.insert(member) {
                continue;
            }
            if member == "*" {
                self.left.insert(entry.to_owned());
                // It matched every member, so the entries in front of it never counted.
                return;
            }
            if SWITCHES_MODEL.contains(&member) {
                self.fallback |= is_allowed;
            } else if known.contains(&member) {
                if !is_allowed {
                    self.left.insert(entry.to_owned());
                }
            } else if member.contains(['.', '*', '?']) {
                self.left.insert(entry.to_owned());
            } else if is_allowed {
                self.allowed.insert(member.to_owned());
            } else {
                self.blocked.insert(member.to_owned());
            }
        }
    }

    /// The new policy, and the entries that it does not hold. Channels of different types can
    /// disagree about a member, while the policy is the same for all of them.
    fn finish(mut self) -> (Map<String, Value>, BTreeSet<String>) {
        let disputed: Vec<_> = self.allowed.intersection(&self.blocked).cloned().collect();
        for member in disputed {
            self.allowed.remove(&member);
            self.blocked.remove(&member);
            self.left.insert(format!("!{member}"));
            self.left.insert(member);
        }
        let mut forwarding = Map::new();
        for (key, members) in [("allowed", self.allowed), ("blocked", self.blocked)] {
            if !members.is_empty() {
                forwarding.insert(key.into(), json!(members));
            }
        }
        if self.fallback {
            forwarding.insert("fallback".into(), true.into());
        }
        (forwarding, self.left)
    }
}
