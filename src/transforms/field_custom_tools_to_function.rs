use crate::transforms::{
    Phase, Transform, TransformConfig, TransformEntry, TransformError, TransformRuntimeContext,
    TransformScope, TransformState, UrpData,
};
use crate::urp::stream_decode::anthropic::CustomToolInputDecoder;
use crate::urp::{
    FunctionDefinition, Node, NodeDelta, NodeHeader, ToolCallType, ToolDefinition, ToolSelector,
    UrpRequest, UrpResponse, UrpStreamEvent,
};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::any::Any;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

const DEFAULT_NAMES: &[&str] = &["apply_patch"];
const INPUT_KEYS: &[&str] = &["input", "patch", "command", "content"];
const APPLY_PATCH_USAGE: &str = "Existing files: `*** Update File: path` with `@@` hunks. Unchanged hunk lines start with one space. `-` deletes. `+` inserts. Do not copy an unchanged line as both `-` and `+`. A hunk whose `-` lines and `+` lines are identical is a no-op. Do not rewrite an existing file as `*** Add File`. Example insert:\n*** Begin Patch\n*** Update File: path/file.py\n@@\n class Terminal:\n     host: str\n+    password: str | None = None\n*** End Patch";

#[derive(Debug, Deserialize)]
struct RawConfig {
    #[serde(default)]
    names: Option<Vec<String>>,
}

struct Config {
    names: HashSet<String>,
    convert_all: bool,
}

impl TransformConfig for Config {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn parse_names(raw: Option<Vec<String>>) -> Result<Config, TransformError> {
    let names = match raw {
        None => DEFAULT_NAMES
            .iter()
            .map(|n| (*n).to_string())
            .collect::<Vec<_>>(),
        Some(list) => list,
    };
    let mut set = HashSet::new();
    let mut convert_all = false;
    for name in names {
        if name.is_empty() {
            return Err(TransformError::InvalidConfig(
                "names entries must be non-empty strings".to_string(),
            ));
        }
        if name == "*" {
            convert_all = true;
            continue;
        }
        set.insert(name);
    }
    Ok(Config {
        names: set,
        convert_all,
    })
}

fn custom_name(tool: &ToolDefinition) -> Option<&str> {
    if tool.tool_type != "custom" {
        return None;
    }
    tool.custom
        .as_ref()
        .map(|c| c.name.as_str())
        .or(tool.name.as_deref())
}

fn should_convert(cfg: &Config, name: &str) -> bool {
    cfg.convert_all || cfg.names.contains(name)
}

fn wrap_input(raw: &str) -> Result<String, TransformError> {
    if let Ok(Value::Object(map)) = crate::urp::tool_call_json::parse_tool_call_json(raw)
        && map.contains_key("input")
    {
        return Ok(raw.to_string());
    }
    crate::urp::tool_call_json::serialize_tool_call_json(&json!({ "input": raw }))
        .map_err(|error| TransformError::Apply(format!("serialize custom tool input: {error}")))
}

fn unwrap_input(raw: &str) -> String {
    if let Ok(value) = crate::urp::tool_call_json::parse_tool_call_json(raw) {
        if let Value::Object(map) = value {
            for key in INPUT_KEYS {
                if let Some(Value::String(s)) = map.get(*key)
                    && (*key == "input" || s.contains("Begin Patch"))
                {
                    return s.clone();
                }
            }
        } else if let Value::String(s) = value {
            return s;
        }
    } else if let Ok(partial) = CustomToolInputDecoder::new().push_fragment(raw) {
        // A call cut off by the token limit leaves the wrapper open.
        return partial;
    }
    raw.to_string()
}

fn strip_xml_invoke(raw: &str) -> &str {
    let trimmed = raw.trim();
    let Some(rest) = trimmed.strip_prefix("<invoke") else {
        return raw;
    };
    let Some(gt) = rest.find('>') else {
        return raw;
    };
    let inner = &rest[gt + 1..];
    inner
        .rsplit_once("</invoke>")
        .map_or(inner, |(body, _)| body)
        .trim()
}

fn normalize_apply_patch(raw: &str) -> String {
    let mut patch = PatchNormalizer::default();
    let mut out = String::with_capacity(raw.len());
    patch.push_lines(strip_xml_invoke(raw), &mut out);
    patch.finish(&mut out);
    out
}

#[derive(Default, PartialEq, Eq)]
enum PatchSection {
    #[default]
    Other,
    AddFile,
    UpdateFile,
}

/// Normalizes an `apply_patch` document that arrives in arbitrary fragments. Returned output is
/// final, so only a line that can still be a directive and a hunk that can still be a no-op wait.
#[derive(Default)]
struct PatchNormalizer {
    /// The document start is known not to be an `<invoke>` wrapper.
    started: bool,
    /// The current line; its first `sent` bytes are in the output.
    line: String,
    sent: usize,
    section: PatchSection,
    /// The `*** Update File` line until the output has a change of that file.
    update_header: String,
    hunk: Option<HeldHunk>,
}

impl PatchNormalizer {
    /// Adds a stream fragment and returns the output it settles. What still waits at the end, and
    /// the whole document of an `<invoke>` wrapper, reach the client with `NodeDone` (STR-15).
    fn push(&mut self, fragment: &str) -> String {
        let mut out = String::new();
        if self.started {
            self.push_lines(fragment, &mut out);
            return out;
        }
        self.line.push_str(fragment);
        let start = self.line.trim_start();
        if !start.starts_with("<invoke") && !"<invoke".starts_with(start) {
            self.started = true;
            let start = std::mem::take(&mut self.line);
            self.push_lines(&start, &mut out);
        }
        out
    }

    fn push_lines(&mut self, text: &str, out: &mut String) {
        let mut rest = text;
        while let Some((end, following)) = rest.split_once('\n') {
            self.line.push_str(end);
            if self.line.ends_with('\r') {
                self.line.pop();
            }
            self.finish_line(out);
            rest = following;
        }
        self.line.push_str(rest);

        // A trailing CR can belong to a CRLF.
        let settled = self.line.strip_suffix('\r').unwrap_or(&self.line);
        if self.sent == 0 {
            let directive = settled
                .trim_start()
                .chars()
                .next()
                .is_none_or(|first| matches!(first, '*' | '@'));
            if directive || self.hunk.is_some() {
                return;
            }
            if self.section == PatchSection::AddFile && lacks_line_prefix(settled) {
                out.push('+');
            }
        }
        out.push_str(&settled[self.sent..]);
        self.sent = settled.len();
    }

    fn finish(&mut self, out: &mut String) {
        if !self.line.is_empty() {
            self.finish_line(out);
        }
        self.settle_hunk(out);
    }

    fn finish_line(&mut self, out: &mut String) {
        let mut line = std::mem::take(&mut self.line);
        match std::mem::take(&mut self.sent) {
            0 => self.push_line(&line, out),
            sent => push_with_newline(out, &line[sent..]),
        }
        line.clear();
        self.line = line;
    }

    fn push_line(&mut self, line: &str, out: &mut String) {
        let trimmed = line.trim();
        if trimmed == "*** End of File" || trimmed.eq_ignore_ascii_case("*** End of File ***") {
            if self.section == PatchSection::AddFile {
                self.section = PatchSection::Other;
            }
        } else if trimmed.starts_with("***") {
            self.settle_hunk(out);
            self.push_directive(line, trimmed, out);
        } else if trimmed.starts_with("@@") {
            self.settle_hunk(out);
            if self.section == PatchSection::UpdateFile {
                self.hunk = Some(HeldHunk {
                    text: format!("{line}\n"),
                    ..Default::default()
                });
            } else {
                self.section = PatchSection::Other;
                push_with_newline(out, line);
            }
        } else if let Some(hunk) = &mut self.hunk {
            if !hunk.push(line) {
                self.release_hunk(out);
            }
        } else {
            if self.section == PatchSection::AddFile && lacks_line_prefix(line) {
                out.push('+');
            }
            push_with_newline(out, line);
        }
    }

    fn push_directive(&mut self, line: &str, trimmed: &str, out: &mut String) {
        if trimmed.starts_with("*** Update File") {
            self.section = PatchSection::UpdateFile;
            self.update_header = format!("{line}\n");
            self.hunk = Some(HeldHunk::default());
            return;
        }
        if self.section == PatchSection::UpdateFile && trimmed.starts_with("*** Move to") {
            // A rename changes the file without any hunk.
            out.push_str(&std::mem::take(&mut self.update_header));
            self.hunk = Some(HeldHunk::default());
        } else {
            self.update_header.clear();
            self.section = if trimmed.starts_with("*** Add File") {
                PatchSection::AddFile
            } else {
                PatchSection::Other
            };
        }
        let marker = ["*** Begin Patch", "*** End Patch"]
            .into_iter()
            .find(|marker| trimmed.starts_with(*marker));
        push_with_newline(out, marker.unwrap_or(line));
    }

    /// Ends the withheld hunk: a no-op is dropped.
    fn settle_hunk(&mut self, out: &mut String) {
        if self.hunk.as_ref().is_some_and(HeldHunk::is_noop) {
            self.hunk = None;
        } else {
            self.release_hunk(out);
        }
    }

    fn release_hunk(&mut self, out: &mut String) {
        if let Some(hunk) = self.hunk.take()
            && !hunk.text.is_empty()
        {
            out.push_str(&std::mem::take(&mut self.update_header));
            out.push_str(&hunk.text);
        }
    }
}

/// An Update File hunk that can still be a no-op, whose `-` lines equal its `+` lines.
#[derive(Default)]
struct HeldHunk {
    text: String,
    /// Change lines of one sign, as ranges of `text`, that no line of the other sign matched yet.
    unmatched: VecDeque<Range<usize>>,
    matched: bool,
}

impl HeldHunk {
    /// Adds a line after the `@@` header. Returns `false` once the hunk is a real change.
    fn push(&mut self, line: &str) -> bool {
        let start = self.text.len();
        push_with_newline(&mut self.text, line);
        if !line.starts_with(['+', '-']) {
            return false;
        }
        let Some(other) = self
            .unmatched
            .front()
            .map(|range| &self.text[range.clone()])
            .filter(|other| other.as_bytes()[0] != line.as_bytes()[0])
        else {
            self.unmatched.push_back(start..start + line.len());
            return true;
        };
        self.matched = other[1..] == line[1..];
        self.unmatched.pop_front();
        self.matched
    }

    fn is_noop(&self) -> bool {
        self.matched && self.unmatched.is_empty()
    }
}

fn push_with_newline(out: &mut String, line: &str) {
    out.push_str(line);
    out.push('\n');
}

/// Whether an Add File content line needs the `+` that Codex requires.
fn lacks_line_prefix(line: &str) -> bool {
    !line.trim_start().starts_with(['+', '-', '\\'])
}

fn apply_patch_tool_description(name: &str, existing: Option<String>) -> Option<String> {
    if name != "apply_patch" {
        return existing;
    }
    match existing {
        Some(text) if text.contains("identical is a no-op") => Some(text),
        Some(text) => Some(format!("{text}\n\n{APPLY_PATCH_USAGE}")),
        None => Some(APPLY_PATCH_USAGE.to_string()),
    }
}

fn function_parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "input": {
                "type": "string",
                "description": "The entire apply_patch document. First line must be exactly `*** Begin Patch`. Last line must be exactly `*** End Patch`. New files use `*** Add File: path` and each content line starts with `+`. Existing files use `*** Update File: path` with `@@` hunks: unchanged lines start with one space, `-` deletes, `+` inserts. Do not copy an unchanged line as both `-` and `+`. Do not rewrite an existing file as Add File."
            }
        },
        "required": ["input"]
    })
}

fn convert_tool_to_function(tool: &mut ToolDefinition, cfg: &Config) {
    let Some(name) = custom_name(tool).map(str::to_string) else {
        return;
    };
    if !should_convert(cfg, &name) {
        return;
    }
    let custom = tool.custom.take();
    let description =
        apply_patch_tool_description(name.as_str(), custom.and_then(|c| c.description));
    tool.tool_type = "function".to_string();
    tool.name = Some(name.clone());
    tool.function = Some(FunctionDefinition {
        response_schema: None,
        name,
        description,
        parameters: Some(function_parameters()),
        strict: None,
        extra_body: Default::default(),
    });
}

fn convert_node_request(node: &mut Node, cfg: &Config) -> Result<(), TransformError> {
    let Node::ToolCall {
        tool_type,
        name,
        arguments,
        ..
    } = node
    else {
        return Ok(());
    };
    if *tool_type == ToolCallType::Custom && should_convert(cfg, name) {
        *arguments = wrap_input(arguments)?;
        *tool_type = ToolCallType::Function;
    }
    Ok(())
}

fn convert_node_response(node: &mut Node, cfg: &Config) {
    let Node::ToolCall {
        tool_type,
        name,
        arguments,
        ..
    } = node
    else {
        return;
    };
    if !should_convert(cfg, name) {
        return;
    }
    if *tool_type == ToolCallType::Function {
        *tool_type = ToolCallType::Custom;
        *arguments = unwrap_input(arguments);
    }
    if name == "apply_patch" {
        *arguments = normalize_apply_patch(arguments);
    }
}

fn apply_request(req: &mut UrpRequest, cfg: &Config) -> Result<(), TransformError> {
    if let Some(tools) = req.tools.as_mut() {
        for tool in tools {
            convert_tool_to_function(tool, cfg);
        }
    }
    for node in &mut req.input {
        convert_node_request(node, cfg)?;
    }
    if let Some(choice) = req.tool_choice.as_mut() {
        for selector in choice.selectors_mut() {
            if let ToolSelector::Custom { name, .. } = selector
                && should_convert(cfg, name)
            {
                selector.convert_custom_to_function();
            }
        }
    }
    Ok(())
}

fn apply_response(resp: &mut UrpResponse, cfg: &Config) {
    for node in &mut resp.output {
        convert_node_response(node, cfg);
    }
}

/// The argument stream of one restored call.
struct StreamedCall {
    /// Absent for a native custom call, whose input has no JSON wrapper.
    wrapper: Option<CustomToolInputDecoder>,
    patch: Option<PatchNormalizer>,
}

impl StreamedCall {
    fn convert(&mut self, arguments: &mut String) -> Result<(), String> {
        if let Some(wrapper) = &mut self.wrapper {
            *arguments = wrapper.push_fragment(arguments)?;
        }
        if let Some(patch) = &mut self.patch {
            *arguments = patch.push(arguments);
        }
        Ok(())
    }
}

#[derive(Default)]
struct StreamState {
    /// `None` after a wrapper other than `{"input": "..."}`: only the complete arguments convert,
    /// so the rest of the call arrives with `NodeDone`.
    calls: HashMap<u32, Option<StreamedCall>>,
}

impl TransformState for StreamState {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    /// Drops a delta whose whole fragment was wrapper syntax or withheld input.
    fn finalize_stream_event(&mut self, event: UrpStreamEvent) -> Vec<UrpStreamEvent> {
        match &event {
            UrpStreamEvent::NodeDelta {
                node_index,
                delta: NodeDelta::ToolCallArguments { arguments },
                usage: None,
                extra_body,
            } if arguments.is_empty()
                && extra_body.is_empty()
                && self.calls.contains_key(node_index) =>
            {
                Vec::new()
            }
            _ => vec![event],
        }
    }
}

fn apply_stream(event: &mut UrpStreamEvent, cfg: &Config, state: &mut StreamState) {
    match event {
        UrpStreamEvent::NodeStart {
            node_index,
            header: NodeHeader::ToolCall {
                tool_type, name, ..
            },
            ..
        } if should_convert(cfg, name) => {
            let call = StreamedCall {
                wrapper: (*tool_type == ToolCallType::Function).then(CustomToolInputDecoder::new),
                patch: (name == "apply_patch").then(PatchNormalizer::default),
            };
            *tool_type = ToolCallType::Custom;
            state.calls.insert(*node_index, Some(call));
        }
        UrpStreamEvent::NodeDelta {
            node_index,
            delta: NodeDelta::ToolCallArguments { arguments },
            ..
        } => {
            let Some(call) = state.calls.get_mut(node_index) else {
                return;
            };
            let converted = call
                .as_mut()
                .is_some_and(|call| call.convert(arguments).is_ok());
            if !converted {
                *call = None;
                arguments.clear();
            }
        }
        UrpStreamEvent::NodeDone {
            node_index, node, ..
        } => {
            state.calls.remove(node_index);
            convert_node_response(node, cfg);
        }
        UrpStreamEvent::ResponseDone { output, .. } => {
            for entry in output {
                convert_node_response(&mut entry.node, cfg);
            }
        }
        _ => {}
    }
}

pub struct FieldCustomToolsToFunctionTransform;

#[async_trait]
impl Transform for FieldCustomToolsToFunctionTransform {
    fn type_id(&self) -> &'static str {
        "field_custom_tools_to_function"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Field: custom tools to function"),
            ("zh", "字段：自定义工具转函数"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Converts Codex freeform/custom tools such as apply_patch into JSON function tools for Grok/CPA-style upstreams, then restores custom tool calls on the response.",
            ),
            (
                "zh",
                "将 Codex 的 apply_patch 等 custom/freeform 工具转成 JSON function，供 Grok/CPA 上游使用，并在响应中恢复为 custom 工具调用。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Request, Phase::Response]
    }

    fn supported_scopes(&self) -> &'static [TransformScope] {
        &[
            TransformScope::Provider,
            TransformScope::Global,
            TransformScope::ApiKey,
        ]
    }

    fn config_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "names": {
                    "type": "array",
                    "items": { "type": "string", "minLength": 1 },
                    "default": ["apply_patch"],
                    "description": "Custom tool names to convert. Omit for apply_patch only. Include \"*\" to convert every custom tool.",
                    "x-localized-description": {
                        "en": "Custom tool names to convert. Omit for apply_patch only. Include \"*\" to convert every custom tool.",
                        "zh": "要转换的自定义工具名称。不设置则只转换 apply_patch。包含 \"*\" 则转换所有自定义工具。",
                        "zh-TW": "要轉換的自訂工具名稱。不設定則只轉換 apply_patch。包含 \"*\" 則轉換所有自訂工具。",
                        "ja": "変換するカスタムツール名。省略すると apply_patch のみを変換します。\"*\" を含めるとすべてのカスタムツールを変換します。"
                    }
                }
            },
            "additionalProperties": false
        })
    }

    fn parse_config(&self, raw: Value) -> Result<Box<dyn TransformConfig>, TransformError> {
        let raw_cfg: RawConfig = serde_json::from_value(raw)
            .map_err(|e| TransformError::InvalidConfig(e.to_string()))?;
        Ok(Box::new(parse_names(raw_cfg.names)?))
    }

    fn init_state(&self) -> Box<dyn TransformState> {
        Box::new(StreamState::default())
    }

    async fn apply(
        &self,
        data: UrpData<'_>,
        phase: Phase,
        _context: &TransformRuntimeContext,
        config: &dyn TransformConfig,
        state: &mut dyn TransformState,
    ) -> Result<(), TransformError> {
        let cfg = config
            .as_any()
            .downcast_ref::<Config>()
            .ok_or_else(|| TransformError::InvalidConfig("internal config type mismatch".into()))?;
        if !cfg.convert_all && cfg.names.is_empty() {
            return Ok(());
        }
        match (phase, data) {
            (Phase::Request, UrpData::Request(req)) => apply_request(req, cfg)?,
            (Phase::Response, UrpData::Response(resp)) => apply_response(resp, cfg),
            (Phase::Response, UrpData::Stream(event)) => {
                let Some(stream_state) = state.as_any_mut().downcast_mut::<StreamState>() else {
                    return Err(TransformError::Apply("invalid stream state".to_string()));
                };
                apply_stream(event, cfg, stream_state);
            }
            _ => {}
        }
        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(FieldCustomToolsToFunctionTransform),
});
