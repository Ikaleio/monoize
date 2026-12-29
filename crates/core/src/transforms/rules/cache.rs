//! Rules that ask an upstream to cache the prompt.

use super::super::{Context, Definition, Outcome, Rule, ToolRenames, invalid, no_config, parse};
use crate::config::ProviderType;
use crate::transforms::{Phase, TransformError, TransformScope};
use crate::urp::{CacheBreakpoint, CachePlacement, Kind, Node, Protocol, Request, Role, Source};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io;
use std::sync::Arc;
use xxhash_rust::xxh3::Xxh3;

/// How many markers a Messages request may hold.
const MESSAGES_LIMIT: usize = 4;

pub const MESSAGES_AUTO: Definition = Definition {
    id: "cache_anthropic_auto",
    name: &[
        ("en", "Auto-cache: Anthropic request"),
        ("zh", "自动缓存：Anthropic 请求"),
        ("zh-TW", "自動快取：Anthropic 請求"),
        ("ja", "自動キャッシュ：Anthropic リクエスト"),
    ],
    description: &[
        (
            "en",
            "Adds top-level cache_control to Anthropic Messages requests so the cache point follows the last eligible block.",
        ),
        (
            "zh",
            "向 Anthropic Messages 请求顶层添加 cache_control，使缓存断点跟随最后一个可缓存块。",
        ),
        (
            "zh-TW",
            "在 Anthropic Messages 請求的頂層加入 cache_control，讓快取中斷點跟隨最後一個可快取的區塊。",
        ),
        (
            "ja",
            "Anthropic Messages リクエストの最上位に cache_control を追加し、キャッシュ可能な最後のブロックにブレークポイントを設定します。",
        ),
    ],
    phases: &[Phase::Request],
    scopes: &[TransformScope::Provider, TransformScope::ApiKey],
    schema: ttl_schema,
    fits: |target| target.provider_type == ProviderType::Messages,
    compile: |_, config| Ok(Arc::new(Marker::new(Spot::Automatic, config)?)),
};

pub const MESSAGES_SYSTEM: Definition = Definition {
    id: "cache_anthropic_system",
    name: &[
        ("en", "Auto-cache: Anthropic system prompt"),
        ("zh", "自动缓存：Anthropic 系统提示词"),
        ("zh-TW", "自動快取：Anthropic 系統提示詞"),
        ("ja", "自動キャッシュ：Anthropic システムプロンプト"),
    ],
    description: &[
        (
            "en",
            "Inserts an Anthropic ephemeral cache_control breakpoint on the last system or developer node so the stable system prefix can be cached.",
        ),
        (
            "zh",
            "在最后一个 system/developer 节点插入 Anthropic ephemeral cache_control 缓存断点，使稳定的系统前缀可以被缓存。",
        ),
        (
            "zh-TW",
            "在最後一個 system 或 developer 節點加上 Anthropic 的 ephemeral 型 cache_control 中斷點，以快取固定的系統前綴。",
        ),
        (
            "ja",
            "最後の system または developer ノードに Anthropic の ephemeral 型の cache_control ブレークポイントを追加し、固定のシステムプレフィックスをキャッシュできるようにします。",
        ),
    ],
    phases: &[Phase::Request],
    scopes: &[TransformScope::Provider, TransformScope::ApiKey],
    schema: ttl_schema,
    fits: |_| true,
    compile: |_, config| Ok(Arc::new(Marker::new(Spot::Instructions, config)?)),
};

pub const MESSAGES_TOOL_USE: Definition = Definition {
    id: "cache_anthropic_tool_use",
    name: &[
        ("en", "Auto-cache: Anthropic tool results"),
        ("zh", "自动缓存：Anthropic 工具结果"),
        ("zh-TW", "自動快取：Anthropic 工具結果"),
        ("ja", "自動キャッシュ：Anthropic ツールの実行結果"),
    ],
    description: &[
        (
            "en",
            "On tool-result submissions, inserts an Anthropic ephemeral cache_control breakpoint on the final tool result.",
        ),
        (
            "zh",
            "在提交工具结果时，于最后一个工具结果插入 Anthropic ephemeral cache_control 缓存断点。",
        ),
        (
            "zh-TW",
            "提交工具結果時，在最後一個結果加上 Anthropic 的 ephemeral 型 cache_control 中斷點。",
        ),
        (
            "ja",
            "ツールの実行結果を送信するとき、最後の結果に Anthropic の ephemeral 型の cache_control ブレークポイントを追加します。",
        ),
    ],
    phases: &[Phase::Request],
    scopes: &[TransformScope::Provider, TransformScope::ApiKey],
    schema: ttl_schema,
    fits: |_| true,
    compile: |_, config| Ok(Arc::new(Marker::new(Spot::LastResult, config)?)),
};

pub const USER_ID: Definition = Definition {
    id: "cache_user_id",
    name: &[
        ("en", "Auto-cache: user identity"),
        ("zh", "自动缓存：用户标识"),
        ("zh-TW", "自動快取：使用者識別碼"),
        ("ja", "自動キャッシュ：ユーザー識別子"),
    ],
    description: &[
        (
            "en",
            "Injects the Monoize username into Anthropic metadata.user_id and the OpenAI user field to improve provider cache affinity; never overwrites existing values.",
        ),
        (
            "zh",
            "将 Monoize 用户名注入 Anthropic metadata.user_id 与 OpenAI user 字段以提升缓存亲和性；不会覆盖已有值。",
        ),
        (
            "zh-TW",
            "將 Monoize 使用者名稱填入 Anthropic 的 metadata.user_id 和 OpenAI 的 user 欄位，讓上游更容易重用快取。已有的值會保留。",
        ),
        (
            "ja",
            "上流でキャッシュを再利用しやすくするため、Anthropic の metadata.user_id と OpenAI の user に Monoize のユーザー名を設定します。既存の値は保持します。",
        ),
    ],
    phases: &[Phase::Request],
    scopes: &[TransformScope::Provider, TransformScope::ApiKey],
    schema: no_config,
    fits: |_| true,
    compile: |_, _| Ok(Arc::new(UserId)),
};

pub const OPENAI_KEY: Definition = Definition {
    id: "cache_openai_prompt",
    name: &[
        ("en", "Auto-cache: OpenAI prompt key"),
        ("zh", "自动缓存：OpenAI prompt 缓存键"),
        ("zh-TW", "自動快取：OpenAI 提示詞快取鍵"),
        ("ja", "自動キャッシュ：OpenAI プロンプトキー"),
    ],
    description: &[
        (
            "en",
            "Derives a deterministic prompt_cache_key and retention for OpenAI Responses/Chat upstreams so repeated prompts hit the provider prompt cache.",
        ),
        (
            "zh",
            "为 OpenAI Responses/Chat 上游生成确定性的 prompt_cache_key 与保留策略，使重复请求命中官方提示词缓存。",
        ),
        (
            "zh-TW",
            "為 OpenAI Responses 和 Chat 上游產生可重現的 prompt_cache_key 並設定保留策略，讓重複的提示詞能命中上游快取。",
        ),
        (
            "ja",
            "OpenAI Responses と Chat 向けに、同じ入力から同じ prompt_cache_key を生成し、保持期間を設定します。繰り返し送信するプロンプトに上流のキャッシュを利用できます。",
        ),
    ],
    phases: &[Phase::Request],
    scopes: EVERYWHERE,
    schema: key_schema,
    fits: |target| {
        matches!(
            target.provider_type,
            ProviderType::Responses | ProviderType::ChatCompletion
        )
    },
    compile: |_, config| {
        let key: PromptKey = parse(config)?;
        if !matches!(key.retention.as_str(), "24h" | "in_memory") {
            return Err(invalid("retention must be '24h' or 'in_memory'"));
        }
        if key.key_prefix.is_empty() {
            return Err(invalid("key_prefix must not be empty"));
        }
        Ok(Arc::new(key))
    },
};

pub const OPENAI_TOOL_USE: Definition = Definition {
    id: "cache_openai_tool_use",
    name: &[
        ("en", "Auto-cache: OpenAI tool results"),
        ("zh", "自动缓存：OpenAI 工具结果"),
        ("zh-TW", "自動快取：OpenAI 工具結果"),
        ("ja", "自動キャッシュ：OpenAI ツールの実行結果"),
    ],
    description: &[
        (
            "en",
            "Inserts explicit OpenAI prompt-cache breakpoints on eligible tool-result content blocks for explicit-breakpoint GPT models.",
        ),
        (
            "zh",
            "为支持显式缓存断点的 GPT 模型，在符合条件的工具结果内容块上插入显式 prompt-cache 断点。",
        ),
        (
            "zh-TW",
            "針對支援明確指定快取中斷點的 GPT 模型，在符合條件的工具結果區塊上加上提示詞快取中斷點。",
        ),
        (
            "ja",
            "キャッシュのブレークポイントを明示的に指定できる GPT モデルで、対象となるツール結果のブロックにプロンプトキャッシュのブレークポイントを追加します。",
        ),
    ],
    phases: &[Phase::Request],
    scopes: EVERYWHERE,
    schema: no_config,
    fits: |target| {
        target.provider_type == ProviderType::Responses
            && target.supports_explicit_cache_breakpoints
    },
    compile: |_, _| Ok(Arc::new(ResultMarkers)),
};

const EVERYWHERE: &[TransformScope] = &[
    TransformScope::Provider,
    TransformScope::Global,
    TransformScope::ApiKey,
];

fn ttl_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "ttl": { "type": "string", "enum": ["5m", "1h"], "default": "5m" }
        },
        "additionalProperties": false
    })
}

/// How many markers the prompt holds, without an automatic one.
fn count_markers(request: &mut Request) -> usize {
    let mut count = 0;
    request.each_marker(&mut |marker| count += usize::from(marker.is_some()));
    count
}

/// Whether the client or a rule turned on the automatic marker of Messages. The implicit mode of
/// OpenAI has the same name, but it is the default there and asks for nothing.
fn has_automatic(request: &Request) -> bool {
    let own = request.native.as_ref().map(|native| native.origin()) == Some(Protocol::Messages);
    request.cache.placement == Some(CachePlacement::Implicit) && (own || request.cache.managed)
}

#[derive(Default, Deserialize)]
enum Ttl {
    /// The default of the provider, which needs no member.
    #[default]
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "1h")]
    OneHour,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct TtlConfig {
    ttl: Ttl,
}

enum Spot {
    /// The top-level marker, which follows the last block.
    Automatic,
    /// The last node of the instructions.
    Instructions,
    /// The tool result that ends the request.
    LastResult,
}

/// Places one marker. A marker of an earlier rule gets the lifetime of this one, so that the rules of
/// a key win over those of its provider. A marker of the client stays as it is.
struct Marker {
    spot: Spot,
    ttl: Option<String>,
}

impl Marker {
    fn new(spot: Spot, config: Value) -> Outcome<Self> {
        let ttl = match parse::<TtlConfig>(config)?.ttl {
            Ttl::FiveMinutes => None,
            Ttl::OneHour => Some("1h".to_owned()),
        };
        Ok(Self { spot, ttl })
    }

    fn mark(&self, slot: &mut Option<CacheBreakpoint>, is_free: bool) {
        let ours = |marker: &CacheBreakpoint| marker.managed;
        if slot.as_ref().map_or(is_free, ours) {
            *slot = Some(CacheBreakpoint {
                ttl: self.ttl.clone(),
                managed: true,
            });
        }
    }
}

impl Rule for Marker {
    fn request(&self, request: &mut Request, _: &Context, _: &mut ToolRenames) -> Outcome<()> {
        let automatic = has_automatic(request);
        let count = count_markers(request);
        let is_free = count + usize::from(automatic) < MESSAGES_LIMIT;
        let nodes = &mut request.input.nodes;
        let node = match self.spot {
            Spot::Automatic => {
                let cache = &mut request.cache;
                if cache.managed || (!automatic && is_free) {
                    cache.placement = Some(CachePlacement::Implicit);
                    cache.ttl.clone_from(&self.ttl);
                    cache.managed = true;
                }
                return Ok(());
            }
            Spot::Instructions => nodes.iter_mut().rfind(|node| {
                matches!(node.role, Role::System | Role::Developer)
                    && matches!(&node.kind, Kind::Text(text) if !text.text.is_empty())
            }),
            Spot::LastResult => nodes
                .last_mut()
                .filter(|node| matches!(node.kind, Kind::ToolResult(_))),
        };
        if let Some(node) = node {
            self.mark(&mut node.cache, is_free);
        }
        Ok(())
    }
}

struct UserId;

impl Rule for UserId {
    fn request(
        &self,
        request: &mut Request,
        context: &Context,
        _: &mut ToolRenames,
    ) -> Outcome<()> {
        if request.user.is_none() && (has_automatic(request) || count_markers(request) > 0) {
            request.user.clone_from(&context.username);
        }
        Ok(())
    }
}

/// How many explicit markers OpenAI takes next to its implicit one, and without it.
const OPENAI_LIMIT: usize = 3;
const OPENAI_EXPLICIT_LIMIT: usize = 4;

struct ResultMarkers;

impl Rule for ResultMarkers {
    /// Marks the last part of each round of tool results, the latest round first. An earlier round
    /// is where the previous request ended, so its marker finds the cache that this one wrote.
    fn request(&self, request: &mut Request, _: &Context, _: &mut ToolRenames) -> Outcome<()> {
        let is_explicit = request.cache.placement == Some(CachePlacement::Explicit);
        let limit = match is_explicit {
            true => OPENAI_EXPLICIT_LIMIT,
            false => OPENAI_LIMIT,
        };
        let mut left = limit.saturating_sub(count_markers(request));
        let is_result = |node: &Node| matches!(node.kind, Kind::ToolResult(_));
        let nodes = &mut request.input.nodes;
        let mut end = nodes.len();
        if !nodes.last().is_some_and(|last| is_result(last)) {
            return Ok(());
        }
        while left > 0 && end > 0 {
            let results = nodes[..end].iter().rev().take_while(|node| is_result(node));
            let start = end - results.count();
            let answers_call = start > 0 && matches!(nodes[start - 1].kind, Kind::ToolCall(_));
            if answers_call
                && let Some(part) = nodes[start..end]
                    .iter_mut()
                    .rev()
                    .find_map(|node| last_part(node))
                && part.cache.is_none()
            {
                part.cache = Some(CacheBreakpoint {
                    ttl: None,
                    managed: true,
                });
                left -= 1;
            }
            let before = nodes[..start].iter().rposition(|node| is_result(node));
            end = before.map_or(0, |last| last + 1);
        }
        Ok(())
    }
}

/// The last part of a tool result that Responses accepts a marker on.
fn last_part(node: &mut Node) -> Option<&mut Node> {
    let Kind::ToolResult(result) = &mut node.kind else {
        return None;
    };
    result.output.iter_mut().rfind(|part| match &part.kind {
        Kind::Text(_) => true,
        Kind::Media(media) => match &media.source {
            Source::Url { .. } | Source::Inline { .. } => true,
            Source::File { scope, .. } => scope.protocol == Protocol::Responses,
            Source::Text { .. } | Source::Blocks { .. } => false,
        },
        _ => false,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum KeyMode {
    /// By the part of the prompt that stays the same.
    Prefix,
    /// By the user and the API key.
    Identity,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct PromptKey {
    retention: String,
    key_prefix: String,
    key_mode: KeyMode,
    include_user_in_key: bool,
    include_full_input_in_key: bool,
}

impl Default for PromptKey {
    fn default() -> Self {
        Self {
            retention: "24h".to_owned(),
            key_prefix: "mzpc".to_owned(),
            key_mode: KeyMode::Prefix,
            include_user_in_key: false,
            include_full_input_in_key: false,
        }
    }
}

fn key_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "retention": { "type": "string", "enum": ["24h", "in_memory"], "default": "24h" },
            "key_prefix": { "type": "string", "default": "mzpc" },
            "key_mode": { "type": "string", "enum": ["prefix", "identity"], "default": "prefix" },
            "include_user_in_key": { "type": "boolean", "default": false },
            "include_full_input_in_key": { "type": "boolean", "default": false }
        },
        "additionalProperties": false
    })
}

impl Rule for PromptKey {
    fn request(
        &self,
        request: &mut Request,
        context: &Context,
        _: &mut ToolRenames,
    ) -> Outcome<()> {
        if request.cache.key.is_none() {
            let digest = self
                .digest(request, context)
                .map_err(|error| TransformError::Apply(format!("prompt cache key: {error}")))?;
            request.cache.key = Some(format!("{}_{digest:032x}", self.key_prefix));
        }
        let retention = &mut request.cache.retention;
        retention.get_or_insert_with(|| self.retention.clone());
        Ok(())
    }
}

impl PromptKey {
    fn digest(&self, request: &Request, context: &Context) -> serde_json::Result<u128> {
        let mut key = Digest(Xxh3::new());
        if matches!(self.key_mode, KeyMode::Identity) {
            key.add(&(&context.username, &context.api_key_id))?;
            return Ok(key.0.digest128());
        }
        key.add(&request.model)?;
        let is_prefix = |node: &&Node| {
            self.include_full_input_in_key || matches!(node.role, Role::System | Role::Developer)
        };
        for node in request.input.iter().take_while(is_prefix) {
            // Markers move from turn to turn, and a layout only holds spelling.
            key.add(&(&node.role, &node.kind))?;
        }
        let client_discovery = matches!(
            context.target.provider_type,
            ProviderType::Responses | ProviderType::ChatCompletion
        ) && request
            .native
            .as_ref()
            .is_some_and(|n| n.origin() == Protocol::Messages)
            && request.client_discovery();
        for tool in &request.tools {
            if client_discovery && tool.deferred == Some(true) {
                continue;
            }
            key.add(&(&tool.name, &tool.description, &tool.spec))?;
        }
        key.add(&request.response_format)?;
        if self.include_user_in_key {
            key.add(&request.user.as_ref().or(context.username.as_ref()))?;
        }
        Ok(key.0.digest128())
    }
}

/// Hashes the JSON form of values without a copy of it.
struct Digest(Xxh3);

impl Digest {
    fn add(&mut self, value: &impl Serialize) -> serde_json::Result<()> {
        serde_json::to_writer(&mut *self, value)
    }
}

impl io::Write for Digest {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
