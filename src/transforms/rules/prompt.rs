//! Rules on the instructions of a request.

use super::super::{Context, Definition, Outcome, Rule, ToolRenames, no_config, parse};
use crate::transforms::{Phase, TransformScope};
use crate::urp::{Kind, Node, Request, Role};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

pub const INJECT_SYSTEM: Definition = Definition {
    id: "prompt_inject_system",
    name: &[
        ("en", "Prompt: inject system prompt"),
        ("zh", "提示词：注入系统提示词"),
        ("zh-TW", "提示詞：插入系統提示詞"),
        ("ja", "プロンプト：システムプロンプトの挿入"),
    ],
    description: &[
        (
            "en",
            "Prepends or appends the configured text to the request system prompt, creating a system node when none exists.",
        ),
        (
            "zh",
            "将配置文本前置或追加到系统提示词；不存在 system 节点时创建新节点。",
        ),
        (
            "zh-TW",
            "在系統提示詞的開頭或結尾加入指定文字。若沒有 system 節點，則建立一個。",
        ),
        (
            "ja",
            "システムプロンプトの先頭または末尾に指定したテキストを追加します。system ノードがない場合は作成します。",
        ),
    ],
    phases: &[Phase::Request],
    scopes: &[TransformScope::Provider, TransformScope::ApiKey],
    schema: || {
        json!({
            "type": "object",
            "properties": {
                "content": { "type": "string", "format": "multiline" },
                "position": { "type": "string", "enum": ["prepend", "append"] }
            },
            "required": ["content", "position"],
            "additionalProperties": false
        })
    },
    fits: |_| true,
    compile: |_, config| Ok(Arc::new(parse::<InjectSystem>(config)?)),
};

pub const STRIP_BILLING_HEADER: Definition = Definition {
    id: "prompt_strip_anthropic_billing_header",
    name: &[
        ("en", "Prompt: strip Anthropic billing header"),
        ("zh", "提示词：移除 Anthropic 计费标记"),
        ("zh-TW", "提示詞：移除 Anthropic 計費標記"),
        ("ja", "プロンプト：Anthropic 課金ヘッダーの削除"),
    ],
    description: &[
        (
            "en",
            "Removes x-anthropic-billing-header lines from system and developer text nodes, dropping nodes that become empty.",
        ),
        (
            "zh",
            "从 system/developer 文本节点中移除 x-anthropic-billing-header 行，并删除因此变空的节点。",
        ),
        (
            "zh-TW",
            "從 system 和 developer 文字節點移除 x-anthropic-billing-header 行，並刪除因此變空的節點。",
        ),
        (
            "ja",
            "system と developer のテキストノードから x-anthropic-billing-header の行を取り除き、空になったノードを削除します。",
        ),
    ],
    phases: &[Phase::Request],
    scopes: &[
        TransformScope::Provider,
        TransformScope::Global,
        TransformScope::ApiKey,
    ],
    schema: no_config,
    fits: |_| true,
    compile: |_, _| Ok(Arc::new(StripBillingHeader)),
};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Position {
    Prepend,
    Append,
}

#[derive(Deserialize)]
struct InjectSystem {
    content: String,
    position: Position,
}

impl Rule for InjectSystem {
    fn request(&self, request: &mut Request, _: &Context, _: &mut ToolRenames) -> Outcome<()> {
        let is_system = |node: &Node| node.role == Role::System;
        let nodes = &request.input.nodes;
        // The text goes behind the node it is next to. A first line that the client has to send,
        // such as the one of Claude Code, stays first.
        let at = match self.position {
            Position::Prepend => nodes.iter().position(is_system).map_or(0, |at| at + 1),
            Position::Append => {
                let last = nodes.iter().rposition(is_system);
                last.map_or(nodes.len(), |at| at + 1)
            }
        };
        let node = Node::text(Role::System, self.content.as_str());
        request.input.insert(at, node);
        Ok(())
    }
}

const HEADER: &str = "x-anthropic-billing-header:";

struct StripBillingHeader;

impl Rule for StripBillingHeader {
    fn request(&self, request: &mut Request, _: &Context, _: &mut ToolRenames) -> Outcome<()> {
        request.input.nodes.retain_mut(|node| {
            let Kind::Text(text) = &node.kind else {
                return true;
            };
            let is_header = |line: &str| line.trim_start().starts_with(HEADER);
            if !matches!(node.role, Role::System | Role::Developer)
                || !text.text.lines().any(is_header)
            {
                return true;
            }
            let lines = text.text.split_inclusive('\n');
            let kept: String = lines.filter(|line| !is_header(line)).collect();
            let kept = kept.trim_matches(['\n', '\r']).to_owned();
            !kept.is_empty() && node.set_text(kept)
        });
        Ok(())
    }
}
