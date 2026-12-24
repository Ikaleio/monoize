//! Rules on the reasoning of the model.

use super::super::output::{Opening, OutputRule, Surface, Verdict, Words};
use super::super::{Context, Definition, Outcome, Rule, ToolRenames, invalid, no_config, parse};
use crate::transforms::{Phase, TransformScope};
use crate::urp::{Kind, Request};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

pub const STRIP_INPUT: Definition = Definition {
    id: "reasoning_strip_input",
    name: &[
        ("en", "Reasoning: strip from request input"),
        ("zh", "推理：移除请求输入中的推理"),
        ("zh-TW", "推理：移除請求輸入中的推理內容"),
        ("ja", "推論：リクエストから推論を削除"),
    ],
    description: &[
        (
            "en",
            "Removes reasoning nodes from the request input before upstream encoding. Counterpart of reasoning_strip_output.",
        ),
        (
            "zh",
            "在上游编码前移除请求输入中的推理节点。与 reasoning_strip_output 对应。",
        ),
        (
            "zh-TW",
            "在編碼為上游格式前，移除請求輸入中的推理節點。與 reasoning_strip_output 對應。",
        ),
        (
            "ja",
            "上流向けにエンコードする前に、リクエストの入力から推論ノードを削除します。出力側では reasoning_strip_output が対応します。",
        ),
    ],
    phases: &[Phase::Request],
    scopes: &[TransformScope::Provider, TransformScope::ApiKey],
    schema: no_config,
    fits: |_| true,
    compile: |_, _| Ok(Arc::new(Strip)),
};

pub const STRIP_OUTPUT: Definition = Definition {
    id: "reasoning_strip_output",
    name: &[
        ("en", "Reasoning: strip from response output"),
        ("zh", "推理：移除响应输出中的推理"),
        ("zh-TW", "推理：移除回應輸出中的推理內容"),
        ("ja", "推論：レスポンスから推論を削除"),
    ],
    description: &[
        (
            "en",
            "Removes reasoning nodes from response output and stream events. Counterpart of reasoning_strip_input.",
        ),
        (
            "zh",
            "移除响应输出与流事件中的推理节点。与 reasoning_strip_input 对应。",
        ),
        (
            "zh-TW",
            "移除回應輸出和串流事件中的推理節點。與 reasoning_strip_input 對應。",
        ),
        (
            "ja",
            "レスポンスの出力とストリームイベントから推論ノードを削除します。入力側では reasoning_strip_input が対応します。",
        ),
    ],
    phases: &[Phase::Response],
    scopes: &[TransformScope::Provider, TransformScope::ApiKey],
    schema: no_config,
    fits: |_| true,
    compile: |_, _| Ok(Arc::new(Strip)),
};

pub const SUMMARY_HEADING: Definition = Definition {
    id: "reasoning_summary_heading",
    name: &[
        ("en", "Reasoning: summary heading"),
        ("zh", "推理：摘要标题"),
        ("zh-TW", "推理：摘要標題"),
        ("ja", "推論：要約の見出し"),
    ],
    description: &[
        (
            "en",
            "Puts a **title** heading in front of a reasoning summary that has none. With derive_title, the first sentence becomes the title.",
        ),
        (
            "zh",
            "为没有标题的推理摘要在开头加上 **title** 标题。开启 derive_title 时，用第一句话作标题。",
        ),
        (
            "zh-TW",
            "在沒有標題的推理摘要開頭加上 **title** 標題。開啟 derive_title 時，以第一句話作為標題。",
        ),
        (
            "ja",
            "見出しのない推論要約の先頭に **title** を追加します。derive_title を有効にすると、最初の文を見出しにします。",
        ),
    ],
    phases: &[Phase::Response],
    scopes: &[
        TransformScope::Provider,
        TransformScope::Global,
        TransformScope::ApiKey,
    ],
    schema: || {
        json!({
            "type": "object",
            "properties": {
                "default_title": { "type": "string", "default": DEFAULT_TITLE },
                "derive_title": { "type": "boolean", "default": false },
                "max_title_chars": { "type": "integer", "minimum": 1, "default": 64 }
            },
            "additionalProperties": false
        })
    },
    fits: |_| true,
    compile: |_, config| {
        let mut titles: Titles = parse(config)?;
        if titles.max_title_chars == 0 {
            return Err(invalid("max_title_chars must be >= 1"));
        }
        titles.default_title = titles.clean(&titles.default_title);
        Ok(Arc::new(titles))
    },
};

struct Strip;

impl Rule for Strip {
    fn request(&self, request: &mut Request, _: &Context, _: &mut ToolRenames) -> Outcome<()> {
        let nodes = &mut request.input.nodes;
        nodes.retain(|node| !matches!(node.kind, Kind::Reasoning(_)));
        Ok(())
    }

    fn output(&self, _: &Context) -> Option<Box<dyn OutputRule>> {
        Some(Box::new(Strip))
    }
}

impl OutputRule for Strip {
    fn open(&mut self, _: u32, opening: &Opening<'_>) -> Outcome<Verdict> {
        Ok(match opening.kind {
            "reasoning" => Verdict::Drop,
            _ => Verdict::Keep,
        })
    }
}

const DEFAULT_TITLE: &str = "Thinking";

#[derive(Clone, Deserialize)]
#[serde(default)]
struct Titles {
    default_title: String,
    derive_title: bool,
    max_title_chars: usize,
}

impl Default for Titles {
    fn default() -> Self {
        Self {
            default_title: DEFAULT_TITLE.to_owned(),
            derive_title: false,
            max_title_chars: 64,
        }
    }
}

impl Rule for Titles {
    fn output(&self, _: &Context) -> Option<Box<dyn OutputRule>> {
        Some(Box::new(Headings {
            titles: self.clone(),
            waiting: HashMap::new(),
        }))
    }
}

struct Headings {
    titles: Titles,
    /// The start of a summary until it shows whether it has a heading. `None` once it did.
    waiting: HashMap<u32, Option<String>>,
}

impl OutputRule for Headings {
    fn open(&mut self, _: u32, opening: &Opening<'_>) -> Outcome<Verdict> {
        Ok(match opening.kind {
            "reasoning" => Verdict::Edit,
            _ => Verdict::Keep,
        })
    }

    fn words(&mut self, at: Words, chunk: &mut String) -> Outcome<bool> {
        if (at.surface, at.part) != (Surface::Summary, 0) {
            return Ok(false);
        }
        let waiting = self.waiting.entry(at.node);
        let Some(start) = waiting.or_insert_with(|| Some(String::new())) else {
            return Ok(false);
        };
        start.push_str(chunk);
        chunk.clear();
        let Some(heading) = self.titles.heading(start, false) else {
            return Ok(false);
        };
        chunk.push_str(&heading);
        chunk.push_str(start);
        self.waiting.insert(at.node, None);
        Ok(!heading.is_empty())
    }

    fn rest(&mut self, at: Words, chunk: &mut String) -> Outcome<bool> {
        if (at.surface, at.part) != (Surface::Summary, 0) {
            return Ok(false);
        }
        let Some(start) = self.waiting.insert(at.node, None).flatten() else {
            return Ok(false);
        };
        let heading = self.titles.heading(&start, true).unwrap_or_default();
        chunk.push_str(&heading);
        chunk.push_str(&start);
        Ok(!heading.is_empty())
    }
}

impl Titles {
    /// The heading to put in front of a summary, which is empty for one that has its own. `None`
    /// while the start does not tell yet.
    fn heading(&self, start: &str, is_complete: bool) -> Option<String> {
        let text = start.trim_start();
        if text.is_empty() {
            return is_complete.then(String::new);
        }
        match own_heading(text) {
            Some(true) => return Some(String::new()),
            Some(false) => {}
            None if is_complete => {}
            None => return None,
        }
        let title = if self.derive_title {
            let end = text
                .find(['.', '!', '?', '\n', '\r'])
                .filter(|end| *end > 0);
            let is_long = text.chars().nth(self.max_title_chars).is_some();
            if end.is_none() && !is_long && !is_complete {
                return None;
            }
            self.clean(&text[..end.unwrap_or(text.len())])
        } else {
            self.default_title.clone()
        };
        Some(format!("**{title}**\n\n"))
    }

    /// Fits a title into one line of Markdown.
    fn clean(&self, title: &str) -> String {
        let line = title.trim().replace(['\n', '\r'], " ").replace('*', "");
        let mut short = line.as_str();
        if let Some((end, _)) = line.char_indices().nth(self.max_title_chars) {
            short = &line[..end];
            short = short
                .rfind(char::is_whitespace)
                .map_or(short, |at| &short[..at]);
        }
        match short.trim() {
            "" => DEFAULT_TITLE.to_owned(),
            title => title.to_owned(),
        }
    }
}

/// Whether a text starts with a heading, which is bold text on a line of its own. Bold text in a
/// sentence is none. `None` when the text is too short to tell.
fn own_heading(text: &str) -> Option<bool> {
    let Some(rest) = text.strip_prefix("**") else {
        return (text != "*").then_some(false);
    };
    let line = rest.split(['\n', '\r']).next().unwrap_or_default();
    match line.find("**") {
        Some(0) => Some(false),
        Some(end) if line[end + 2..].is_empty() => (rest.len() > line.len()).then_some(true),
        Some(_) => Some(false),
        None => (rest.len() > line.len()).then_some(false),
    }
}
