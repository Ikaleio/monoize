use crate::urp::capabilities::CustomToolsLowering;
use crate::urp::stream_decode::anthropic::CustomToolInputDecoder;
use crate::urp::{
    FunctionDefinition, Node, NodeDelta, NodeHeader, ToolCallType, ToolDefinition, ToolSelector,
    UrpRequest, UrpResponse, UrpStreamEvent,
};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::ops::Range;

const INPUT_KEYS: &[&str] = &["input", "patch", "command", "content"];
const APPLY_PATCH_USAGE: &str = "Existing files: `*** Update File: path` with `@@` hunks. Unchanged hunk lines start with one space. `-` deletes. `+` inserts. Do not copy an unchanged line as both `-` and `+`. A hunk whose `-` lines and `+` lines are identical is a no-op. Do not rewrite an existing file as `*** Add File`. Example insert:\n*** Begin Patch\n*** Update File: path/file.py\n@@\n class Terminal:\n     host: str\n+    password: str | None = None\n*** End Patch";

fn custom_name(tool: &ToolDefinition) -> Option<&str> {
    if tool.tool_type != "custom" {
        return None;
    }
    tool.custom
        .as_ref()
        .map(|c| c.name.as_str())
        .or(tool.name.as_deref())
}

fn should_convert(cfg: &CustomToolsLowering, name: &str) -> bool {
    match &cfg.names {
        None => name == "apply_patch",
        Some(names) => names.iter().any(|item| item == "*" || item == name),
    }
}

fn wrap_input(raw: &mut String) -> Result<(), String> {
    if let Ok(Value::Object(map)) = crate::urp::tool_call_json::parse_tool_call_json(raw)
        && map.contains_key("input")
    {
        return Ok(());
    }
    *raw = crate::urp::tool_call_json::serialize_tool_call_json(&json!({"input": raw}))
        .map_err(|error| format!("serialize custom tool input: {error}"))?;
    Ok(())
}

fn unwrap_input(raw: String) -> String {
    match crate::urp::tool_call_json::parse_tool_call_json(&raw) {
        Ok(Value::Object(mut map)) => {
            for key in INPUT_KEYS {
                if let Some(Value::String(s)) = map.remove(*key)
                    && (*key == "input" || s.contains("Begin Patch"))
                {
                    return s;
                }
            }
        }
        Ok(Value::String(s)) => return s,
        Err(_) => {
            // A call cut off by the token limit leaves the wrapper open.
            if let Ok(partial) = CustomToolInputDecoder::new().push_fragment(&raw) {
                return partial;
            }
        }
        _ => {}
    }
    raw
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

fn convert_tool_to_function(tool: &mut ToolDefinition, cfg: &CustomToolsLowering) {
    let Some(name) = custom_name(tool) else {
        return;
    };
    if !should_convert(cfg, name) {
        return;
    }
    let name = name.to_owned();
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

fn convert_node_request(node: &mut Node, cfg: &CustomToolsLowering) -> Result<(), String> {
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
        wrap_input(arguments)?;
        *tool_type = ToolCallType::Function;
    }
    Ok(())
}

fn convert_node_response(node: &mut Node, cfg: &CustomToolsLowering) {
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
        *arguments = unwrap_input(std::mem::take(arguments));
    }
    if name == "apply_patch" {
        *arguments = normalize_apply_patch(arguments);
    }
}

pub(super) fn apply_request(req: &mut UrpRequest, cfg: &CustomToolsLowering) -> Result<(), String> {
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

pub(super) fn apply_response(resp: &mut UrpResponse, cfg: &CustomToolsLowering) {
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

pub(super) struct StreamState {
    lowering: CustomToolsLowering,
    /// `None` after a wrapper other than `{"input": "..."}`: only the complete arguments convert,
    /// so the rest of the call arrives with `NodeDone`.
    calls: HashMap<u32, Option<StreamedCall>>,
}

impl StreamState {
    pub(super) fn new(lowering: CustomToolsLowering) -> Self {
        Self {
            lowering,
            calls: HashMap::new(),
        }
    }

    /// Suppress a delta only when it contained nothing but wrapper syntax or withheld input.
    pub(super) fn keep_event(&mut self, event: &mut UrpStreamEvent) -> bool {
        match event {
            UrpStreamEvent::NodeStart {
                node_index,
                header:
                    NodeHeader::ToolCall {
                        tool_type, name, ..
                    },
                ..
            } if should_convert(&self.lowering, name) => {
                let call = StreamedCall {
                    wrapper: (*tool_type == ToolCallType::Function)
                        .then(CustomToolInputDecoder::new),
                    patch: (name == "apply_patch").then(PatchNormalizer::default),
                };
                *tool_type = ToolCallType::Custom;
                self.calls.insert(*node_index, Some(call));
            }
            UrpStreamEvent::NodeDelta {
                node_index,
                delta: NodeDelta::ToolCallArguments { arguments },
                usage,
                extra_body,
            } => {
                let Some(call) = self.calls.get_mut(node_index) else {
                    return true;
                };
                if !call
                    .as_mut()
                    .is_some_and(|call| call.convert(arguments).is_ok())
                {
                    *call = None;
                    arguments.clear();
                }
                return !arguments.is_empty() || usage.is_some() || !extra_body.is_empty();
            }
            UrpStreamEvent::NodeDone {
                node_index, node, ..
            } => {
                self.calls.remove(node_index);
                convert_node_response(node, &self.lowering);
            }
            UrpStreamEvent::ResponseDone { output, .. } => {
                for entry in output {
                    convert_node_response(&mut entry.node, &self.lowering);
                }
            }
            _ => {}
        }
        true
    }
}
