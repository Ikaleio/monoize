//! Rules that the types cannot hold by themselves. Release builds leave them out.
//!
//! - [`request`], [`response`] and [`StreamCheck`] hold for every value, also after a transform.
//! - [`decoded_request`] and [`decoded_response`] add what only a decoder has to observe.
//! - [`untaken`], [`edits`] and [`same_nodes`] test a codec. A codec that forgets a member passes
//!   every round trip, because the member stays in the layout.
//!
//! Every function returns one line per broken rule, which starts with its place.

mod codec;
mod stream;

pub use codec::{edits, same_nodes, untaken};
pub use stream::StreamCheck;

use super::{
    Citation, End, Executor, FinishReason, Kind, Media, Medium, Node, Place, Request, Response,
    Role, Source, Status, TokenCounts, Tool, ToolResult, ToolSpec, ToolStatus, Transcript, Usage,
};
use std::collections::BTreeSet;
use std::fmt::Display;

#[derive(Debug, Default)]
struct Report(Vec<String>);

pub fn request(request: &Request) -> Vec<String> {
    let mut report = Report::default();
    report.transcript(&request.input);
    for (index, tool) in request.tools.iter().enumerate() {
        report.tool(&format!("tools.{index}"), tool);
    }
    report.0
}

pub fn response(response: &Response) -> Vec<String> {
    let mut report = Report::default();
    report.output(&response.output);
    report.end(&response.end);
    report.0
}

pub fn decoded_request(value: &Request) -> Vec<String> {
    let mut report = Report(request(value));
    report.decoded(&value.input);
    report.rule(value.extra.is_empty(), "extra", "belongs to the operator");
    report.0
}

pub fn decoded_response(value: &Response) -> Vec<String> {
    let mut report = Report(response(value));
    report.decoded(&value.output);
    let extra = &value.head.extra;
    report.rule(extra.is_empty(), "extra", "belongs to the operator");
    report.0
}

impl Report {
    fn rule(&mut self, holds: bool, place: impl Display, rule: impl Display) {
        if !holds {
            self.0.push(format!("{place}: {rule}"));
        }
    }

    fn decoded(&mut self, transcript: &Transcript) {
        let used: Vec<_> = transcript
            .nodes
            .iter()
            .filter_map(|node| node.msg)
            .collect();
        for id in 0..transcript.messages.len() {
            let has_node = used.iter().any(|msg| msg.0 as usize == id);
            self.rule(has_node, format_args!("messages.{id}"), "has no node");
        }
        self.rule(used.is_sorted(), "messages", "are out of order");
        for (index, node) in transcript.nodes.iter().enumerate() {
            let fits = node
                .native
                .as_ref()
                .is_none_or(|native| node.layout(native.origin()).is_some());
            self.rule(
                fits,
                format_args!("nodes.{index}"),
                "has a layout that was not attached with `with_native`",
            );
        }
    }

    fn output(&mut self, output: &Transcript) {
        self.transcript(output);
        let instructions = output
            .messages
            .iter()
            .any(|message| message.place == Place::Instructions);
        self.rule(!instructions, "messages", "instructions are not output");
    }

    fn transcript(&mut self, transcript: &Transcript) {
        let mut closed = BTreeSet::new();
        let mut conversation = false;
        let mut start = 0;
        for (message, run) in transcript.runs() {
            let place = format!("nodes.{start}");
            if let Some(id) = run[0].msg {
                self.rule(
                    message.is_some(),
                    &place,
                    "names a message that does not exist",
                );
                self.rule(
                    closed.insert(id),
                    &place,
                    "continues a message after other nodes",
                );
            }
            let instructions = message.is_some_and(|m| m.place == Place::Instructions);
            self.rule(
                !(instructions && conversation),
                &place,
                "instructions come first",
            );
            conversation |= !instructions;
            if run.iter().any(|node| node.kind == Kind::Empty) {
                let alone = run.len() == 1 && message.is_some();
                self.rule(alone, &place, "`empty` is the only node of a message");
            }
            for (offset, node) in run.iter().enumerate() {
                let place = format!("nodes.{}", start + offset);
                self.node(&place, node);
                if let Kind::Reasoning(reasoning) = &node.kind
                    && reasoning.continues
                {
                    let follows = offset
                        .checked_sub(1)
                        .is_some_and(|before| matches!(run[before].kind, Kind::Reasoning(_)));
                    self.rule(follows, &place, "continues no reasoning node");
                }
            }
            start += run.len();
        }
    }

    fn node(&mut self, place: &str, node: &Node) {
        self.rule(
            role_fits(node),
            place,
            format_args!("cannot have the role {:?}", node.role),
        );
        match &node.kind {
            Kind::Text(text) => {
                let length = text.text.chars().count() as u64;
                for citation in &text.citations {
                    self.citation(place, citation, length);
                }
            }
            Kind::Media(media) => self.media(place, node, media),
            Kind::Reasoning(reasoning) => {
                self.rule(
                    node.signature.is_none(),
                    place,
                    "keeps its signature in `sealed`",
                );
                let withheld = reasoning.text.is_empty() && reasoning.summary.is_empty();
                self.rule(
                    !reasoning.redacted || withheld,
                    place,
                    "is redacted but has text",
                );
            }
            Kind::ToolCall(call) => {
                self.rule(
                    call.call_id.as_deref() != Some(""),
                    place,
                    "has an empty call id",
                );
                self.rule(!call.name.is_empty(), place, "calls a tool without a name");
            }
            Kind::ToolResult(result) => self.tool_result(place, result),
            Kind::Opaque(_) => {
                self.rule(
                    node.native.is_none(),
                    place,
                    "keeps the native object twice",
                );
            }
            Kind::Empty => {
                self.rule(node.signature.is_none(), place, "signs nothing");
            }
            Kind::Refusal(_)
            | Kind::BuiltinCall(_)
            | Kind::BuiltinResult(_)
            | Kind::ConfigUpdate(_)
            | Kind::Compaction(_) => {}
        }
    }

    fn citation(&mut self, place: &str, citation: &Citation, length: u64) {
        let fits = citation
            .answer
            .is_none_or(|span| span.start <= span.end && span.end <= length);
        self.rule(fits, place, "has a citation outside of its text");
    }

    fn media(&mut self, place: &str, node: &Node, media: &Media) {
        match &media.source {
            Source::Url { url } => {
                self.rule(
                    !url.starts_with("data:"),
                    place,
                    "has a data URL as an address",
                );
            }
            Source::Inline { data } => {
                let is_base64 = crate::media::bytes::is_base64(data);
                self.rule(is_base64, place, "is not standard padded Base64");
            }
            Source::Text { .. } => {}
            Source::Blocks { blocks } => {
                for (index, block) in blocks.iter().enumerate() {
                    let place = format!("{place}.blocks.{index}");
                    self.part(&place, block, &node.role);
                }
            }
            Source::File { .. } => {}
        }
        if matches!(media.source, Source::Text { .. } | Source::Blocks { .. }) {
            self.rule(
                media.medium == Medium::Document,
                place,
                "only a document has text",
            );
        }
        if media.generated.is_some() {
            self.rule(
                node.role == Role::Assistant,
                place,
                "only the model generates media",
            );
        }
    }

    /// A node inside another node.
    fn part(&mut self, place: &str, node: &Node, role: &Role) {
        let plain = matches!(node.kind, Kind::Text(_) | Kind::Media(_) | Kind::Opaque(_))
            || (*role == Role::Tool && matches!(node.kind, Kind::ConfigUpdate(_)));
        self.rule(
            plain,
            place,
            "only text, media, tool references and opaque nodes can be a part",
        );
        self.rule(node.role == *role, place, "has another role than its owner");
        self.rule(
            node.msg.is_none(),
            place,
            "names a message inside of a node",
        );
        self.node(place, node);
    }

    fn tool_result(&mut self, place: &str, result: &ToolResult) {
        self.rule(
            result.call_id.as_deref() != Some(""),
            place,
            "has an empty call id",
        );
        if let Some(status) = &result.status {
            let failed = *status == ToolStatus::Failed;
            let agrees = !failed || result.is_error;
            self.rule(agrees, place, "failed without `is_error`");
        }
        for (index, part) in result.output.iter().enumerate() {
            self.part(&format!("{place}.output.{index}"), part, &Role::Tool);
        }
    }

    fn tool(&mut self, place: &str, tool: &Tool) {
        match &tool.spec {
            ToolSpec::Builtin { origin, .. } => {
                let origins_agree = tool
                    .native
                    .as_ref()
                    .is_none_or(|native| native.origin() == *origin);
                self.rule(origins_agree, place, "names another origin than its layout");
            }
            ToolSpec::Namespace { tools } => {
                self.rule(tool.name.is_some(), place, "is a namespace without a name");
                for (index, tool) in tools.iter().enumerate() {
                    self.tool(&format!("{place}.tools.{index}"), tool);
                }
            }
            ToolSpec::Function { .. } | ToolSpec::Custom { .. } => {
                self.rule(tool.name.is_some(), place, "has no name");
            }
        }
    }

    fn end(&mut self, end: &End) {
        let cut_short = matches!(
            end.finish,
            Some(FinishReason::Length | FinishReason::ContentFilter | FinishReason::ContextLimit)
        );
        let complete = end.status == Status::Completed;
        self.rule(
            !(cut_short && complete),
            "end",
            "a cut response is not complete",
        );
        self.rule(
            end.error.is_none() || !complete,
            "end",
            "an error is not complete",
        );
        if let Some(usage) = &end.usage {
            self.usage(usage);
        }
    }

    fn usage(&mut self, usage: &Usage) {
        self.counts("usage", &usage.counts);
        for (index, run) in usage.iterations.iter().enumerate() {
            self.counts(&format!("usage.iterations.{index}"), &run.counts);
        }
    }

    fn counts(&mut self, place: &str, counts: &TokenCounts) {
        let within =
            |part: Option<u64>, total: Option<u64>| part.unwrap_or(0) <= total.unwrap_or(0);
        let cached = counts.cache_read.unwrap_or(0) + counts.cache_write.unwrap_or(0);
        self.rule(
            within(Some(cached + counts.tool_prompt.unwrap_or(0)), counts.input),
            place,
            "input leaves out cached or tool tokens",
        );
        self.rule(
            within(counts.reasoning, counts.output),
            place,
            "output leaves out reasoning tokens",
        );
        let by_lifetime = [
            counts.cache_write_5m,
            counts.cache_write_30m,
            counts.cache_write_1h,
            counts.cache_write_12h,
        ];
        let by_lifetime = by_lifetime.into_iter().flatten().sum::<u64>();
        self.rule(
            within(Some(by_lifetime), counts.cache_write),
            place,
            "`cache_write` leaves out counts by lifetime",
        );
    }
}

/// See [`Role`].
fn role_fits(node: &Node) -> bool {
    let role = &node.role;
    match &node.kind {
        Kind::ToolResult(_) => *role == Role::Tool,
        Kind::BuiltinResult(result) => match result.executor {
            Executor::Provider => *role == Role::Assistant,
            Executor::Client => *role == Role::Tool,
        },
        Kind::Reasoning(_)
        | Kind::Refusal(_)
        | Kind::ToolCall(_)
        | Kind::BuiltinCall(_)
        | Kind::Compaction(_) => *role == Role::Assistant,
        Kind::ConfigUpdate(update) if *role == Role::Tool => update.tool_reference().is_some(),
        Kind::ConfigUpdate(_) => *role != Role::Assistant,
        Kind::Text(_) | Kind::Media(_) | Kind::Empty | Kind::Opaque(_) => true,
    }
}
