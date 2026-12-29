//! A complete response. A stream carries the same three parts at different times.

use super::{BuiltinTool, Native, Protocol, Transcript, is_false};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub head: Head,
    pub output: Transcript,
    pub end: End,
}

/// What is known when a response starts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Head {
    pub id: String,
    /// The model that answered.
    pub model: String,
    /// The model that the request named, when a provider fallback answered instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_model: Option<String>,
    /// Unix seconds. Absent when the provider sent none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<i64>,
    /// Members that an operator adds to the client body. No decoder writes here.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
    /// The layout of the complete response object, also in a stream, where it only exists when the
    /// decoder saw or assembled the whole object. The layout of a single frame is in
    /// [`Frame::native`](super::Frame::native), and one never stands in for the other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}

/// What is known when a response ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct End {
    /// `Incomplete` when `finish` is a limit or a filter.
    pub status: Status,
    /// Why the model stopped. The layout keeps a more specific native reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<FinishReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_sequence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// The final output leaves out nodes that the stream already showed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub retracted: bool,
    /// Resumes a paused response, through [`ServerHistory`](super::ServerHistory).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<String>,
}

impl End {
    /// There is no default, because a forgotten status would call a broken answer complete.
    pub fn new(status: Status) -> Self {
        Self {
            status,
            finish: None,
            stop_sequence: None,
            error: None,
            usage: None,
            retracted: false,
            continuation: None,
        }
    }
}

open_enum! {
    Status {
        Completed = "completed",
        Incomplete = "incomplete",
        Failed = "failed",
        Cancelled = "cancelled",
        Queued = "queued",
        InProgress = "in_progress",
    }
}

open_enum! {
    FinishReason {
        Stop = "stop",
        StopSequence = "stop_sequence",
        Length = "length",
        ToolCalls = "tool_calls",
        ContentFilter = "content_filter",
        Refusal = "refusal",
        ContextLimit = "context_limit",
        /// The provider paused its own work and expects the same conversation back.
        Paused = "paused",
        Compaction = "compaction",
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ApiError {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// The class, such as `invalid_request_error`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    /// HTTP headers that an error frame on a socket carries in its body, such as `retry-after`.
    /// Names and values stand as they came: a value can be a string, a number or a list.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub headers: Map<String, Value>,
    /// The error object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
    /// The body around it, when the error was the answer to a request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Native>,
}

/// Token counts. A missing count means that the provider did not report it, which is not zero.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    /// The totals at the top of the native usage object. When `iterations` are present, a provider
    /// may leave some runs out here, so bill by [`Usage::billable`].
    pub counts: TokenCounts,
    /// Every model run behind the response, when the provider lists them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub iterations: Vec<UsageIteration>,
    /// Provider tools that are billed apart from tokens.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolUsage>,
    /// What the provider applied, which may differ from what the request asked for.
    #[serde(default, skip_serializing_if = "Service::is_empty")]
    pub service: Service,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}

impl Usage {
    /// Whether the provider reported any tokens. A usage object can also hold nothing but a tier.
    pub fn has_counts(&self) -> bool {
        let mut runs = self.billable();
        runs.any(|(_, counts)| counts.input.is_some() || counts.output.is_some())
    }

    /// The model runs to bill, each with its own model where the provider names one.
    pub fn billable(&self) -> impl Iterator<Item = (Option<&str>, &TokenCounts)> {
        let total = self.iterations.is_empty().then_some((None, &self.counts));
        let runs = self.iterations.iter();
        total
            .into_iter()
            .chain(runs.map(|run| (run.model.as_deref(), &run.counts)))
    }

    /// All model runs together, for a protocol that reports only totals.
    pub fn total(&self) -> TokenCounts {
        let mut total = TokenCounts::default();
        self.billable().for_each(|(_, run)| total.add(run));
        total
    }
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct UsageIteration {
    /// What the run was for, such as `message` or `compaction`.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub counts: TokenCounts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<Native>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolUsage {
    pub tool: BuiltinTool,
    /// Calls that ran, not calls that the model asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calls: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u64>,
    /// Tokens of a model that the tool ran, which `counts` leaves out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<Box<TokenCounts>>,
}

open_enum! {
    /// Which capacity serves a request. Read and write native names with [`Tier::read`],
    /// [`Tier::requested`] and [`Tier::reported`], because the same word means different tiers.
    Tier {
        /// The provider decides.
        Auto = "auto",
        Standard = "standard",
        /// Faster, for a higher price.
        Priority = "priority",
        Ultrafast = "ultrafast",
        /// Slower, for a lower price.
        Flex = "flex",
        Scale = "scale",
        Batch = "batch",
    }
}

impl Tier {
    /// The tier that `protocol` calls `name`.
    pub fn read(protocol: Protocol, name: &str) -> Self {
        match (protocol, name) {
            (Protocol::ChatCompletion | Protocol::Responses, "default")
            | (Protocol::Messages, "standard_only")
            | (Protocol::Gemini, "unspecified") => Self::Standard,
            (Protocol::ChatCompletion | Protocol::Responses, "fast") => Self::Priority,
            _ => Self::from(name.to_owned()),
        }
    }

    /// The name of the tier in a request. `None` when `protocol` has no such tier, which the
    /// encoder lists as a loss.
    pub fn requested(&self, protocol: Protocol) -> Option<&'static str> {
        match (protocol, self) {
            (Protocol::Messages, Self::Auto) => Some("auto"),
            (Protocol::Messages, Self::Standard) => Some("standard_only"),
            (Protocol::Messages, _) => None,
            _ => self.reported(protocol),
        }
    }

    /// The name of the tier in a response.
    pub fn reported(&self, protocol: Protocol) -> Option<&'static str> {
        use Protocol::{ChatCompletion, Gemini, Messages, Responses};
        match (protocol, self) {
            (ChatCompletion | Responses, Self::Auto) => Some("auto"),
            (ChatCompletion | Responses, Self::Standard) => Some("default"),
            (ChatCompletion | Responses, Self::Ultrafast) => Some("ultrafast"),
            (ChatCompletion | Responses, Self::Scale) => Some("scale"),
            (ChatCompletion | Responses | Gemini, Self::Flex) => Some("flex"),
            (ChatCompletion | Responses | Gemini | Messages, Self::Priority) => Some("priority"),
            (Gemini | Messages, Self::Standard) => Some("standard"),
            (Messages, Self::Batch) => Some("batch"),
            _ => None,
        }
    }
}

/// The class of service, which decides the price of every token.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<Tier>,
    /// The fast mode of Messages, which is not a tier and has a price of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<String>,
    /// Where the model runs, such as `us`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
}

impl Service {
    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// `input` and `output` include every other count of their side, also when the provider leaves some
/// out of its own total. `cache_write` includes the counts by lifetime.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TokenCounts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_5m: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_30m: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_1h: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_12h: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_prompt: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_prediction: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejected_prediction: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_by_medium: Option<MediumCounts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_by_medium: Option<MediumCounts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_prompt_by_medium: Option<MediumCounts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_by_medium: Option<MediumCounts>,
}

impl TokenCounts {
    pub fn add(&mut self, run: &Self) {
        for (total, count) in [
            (&mut self.input, run.input),
            (&mut self.output, run.output),
            (&mut self.cache_read, run.cache_read),
            (&mut self.cache_write, run.cache_write),
            (&mut self.cache_write_5m, run.cache_write_5m),
            (&mut self.cache_write_30m, run.cache_write_30m),
            (&mut self.cache_write_1h, run.cache_write_1h),
            (&mut self.cache_write_12h, run.cache_write_12h),
            (&mut self.tool_prompt, run.tool_prompt),
            (&mut self.reasoning, run.reasoning),
            (&mut self.safety, run.safety),
            (&mut self.accepted_prediction, run.accepted_prediction),
            (&mut self.rejected_prediction, run.rejected_prediction),
        ] {
            add_count(total, count);
        }
        for (total, counts) in [
            (&mut self.input_by_medium, &run.input_by_medium),
            (&mut self.cache_read_by_medium, &run.cache_read_by_medium),
            (&mut self.tool_prompt_by_medium, &run.tool_prompt_by_medium),
            (&mut self.output_by_medium, &run.output_by_medium),
        ] {
            if let Some(counts) = counts {
                total.get_or_insert_default().add(counts);
            }
        }
    }
}

/// A count that no run reported stays unreported.
fn add_count(total: &mut Option<u64>, count: Option<u64>) {
    if let Some(count) = count {
        let total = total.get_or_insert_default();
        *total = total.saturating_add(count);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MediumCounts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<u64>,
}

impl MediumCounts {
    fn add(&mut self, run: &Self) {
        add_count(&mut self.text, run.text);
        add_count(&mut self.image, run.image);
        add_count(&mut self.audio, run.audio);
        add_count(&mut self.video, run.video);
        add_count(&mut self.document, run.document);
    }
}
