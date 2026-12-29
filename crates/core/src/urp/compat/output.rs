//! The rules for every response: what they undo or repair of the upstream, and what the client
//! wants. The rules of operators and users run between the two.

use super::markdown::{ReadImages, WriteImages};
use super::think::{ReadThoughts, WriteThoughts};
use super::tools::Aliases;
use super::wire::{DownstreamChatReasoningWire, ResolvedDownstreamWire};
use crate::transforms::TransformError;
use crate::transforms::output::{Opening, OutputRule, Verdict};
use crate::urp::{Protocol, Sealed, capabilities::ResolvedModelCapabilities};

/// The rules that run first, in their order. `sealed_by` is the upstream model, when the key wants
/// sealed state to name its issuer. Portable clients keep the vendor's own signatures intact.
pub fn upstream_rules(
    capabilities: &ResolvedModelCapabilities,
    aliases: Aliases,
    sealed_by: Option<&str>,
    native: bool,
) -> Vec<Box<dyn OutputRule>> {
    let mut rules: Vec<Box<dyn OutputRule>> = Vec::new();
    if !aliases.is_empty() {
        rules.push(aliases.restore());
    }
    if let Some(tag) = &capabilities.chat_think_xml_tag {
        rules.push(Box::new(ReadThoughts::new(tag)));
    }
    if capabilities.extract_markdown_images {
        rules.push(Box::new(ReadImages::default()));
    }
    if let Some(model) = sealed_by {
        rules.push(Box::new(NameIssuer {
            model: model.to_owned(),
            native,
        }));
    }
    rules
}

/// The rules that run last, in their order.
pub fn client_rules(client: Protocol, wire: &ResolvedDownstreamWire) -> Vec<Box<dyn OutputRule>> {
    let mut rules: Vec<Box<dyn OutputRule>> = Vec::new();
    if wire.strip_encrypted_reasoning {
        rules.push(Box::new(StripState));
    }
    if wire.assistant_images_to_markdown {
        rules.push(Box::new(WriteImages {
            template: wire.assistant_image_markdown_template.clone(),
        }));
    }
    if client == Protocol::Responses && wire.responses_content_to_summary {
        rules.push(Box::new(ShowSummary));
    }
    if client == Protocol::ChatCompletion
        && wire.chat_reasoning_wire == DownstreamChatReasoningWire::ThinkXml
    {
        rules.push(Box::new(WriteThoughts::new(&wire.chat_think_xml_tag)));
    }
    rules
}

/// Names the model that sealed a state. The encoder then wraps the state, so that the next request
/// does not hand it to another model.
struct NameIssuer {
    model: String,
    native: bool,
}

impl OutputRule for NameIssuer {
    fn seal(&mut self, sealed: &mut Sealed) -> bool {
        // Another gateway's envelope needs its own outer layer even on a native route.
        if !self.native || crate::urp::codec::seal::enveloped(&sealed.value) {
            sealed.model.get_or_insert_with(|| self.model.clone());
        }
        true
    }
}

struct StripState;

impl OutputRule for StripState {
    fn seal(&mut self, _: &mut Sealed) -> bool {
        false
    }
}

/// Shows raw reasoning as a summary, for a client that reads only the latter.
struct ShowSummary;

impl OutputRule for ShowSummary {
    fn open(&mut self, _: u32, opening: &Opening<'_>) -> Result<Verdict, TransformError> {
        Ok(match opening.kind {
            "reasoning" => Verdict::Summarize,
            _ => Verdict::Keep,
        })
    }
}
