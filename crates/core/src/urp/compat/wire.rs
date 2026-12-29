//! How a client wants its answers, as an operator or a user sets it.

use crate::glob::case_sensitive_glob_match;
use crate::urp::codec::ReasoningCopy;
use serde::{Deserialize, Serialize};

/// Where a Chat answer has its reasoning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownstreamChatReasoningWire {
    Standard,
    ReasoningContent,
    SummaryOnly,
    ThinkXml,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DownstreamWireOptions {
    #[serde(flatten)]
    pub options: DownstreamWireFlatOptions,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_overrides: Vec<ScopedDownstreamWireOverride>,
}

impl std::ops::Deref for DownstreamWireOptions {
    type Target = DownstreamWireFlatOptions;

    fn deref(&self) -> &Self::Target {
        &self.options
    }
}

impl std::ops::DerefMut for DownstreamWireOptions {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.options
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedDownstreamWireOverride {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub models: Vec<String>,
    #[serde(flatten)]
    pub options: DownstreamWireFlatOptions,
}

fn default_enabled() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DownstreamWireFlatOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sse_max_frame_length: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strip_encrypted_reasoning: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_reasoning_wire: Option<DownstreamChatReasoningWire>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_think_xml_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub responses_content_to_summary: Option<bool>,
    /// Append cited links for Responses clients that do not display URL annotations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub responses_search_links: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assistant_images_to_markdown: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extract_markdown_images: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assistant_image_markdown_template: Option<String>,
}

/// The options that hold for one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDownstreamWire {
    pub sse_max_frame_length: Option<usize>,
    pub strip_encrypted_reasoning: bool,
    pub chat_reasoning_wire: DownstreamChatReasoningWire,
    pub chat_think_xml_tag: String,
    pub responses_content_to_summary: bool,
    pub responses_search_links: bool,
    pub assistant_images_to_markdown: bool,
    pub extract_markdown_images: bool,
    pub assistant_image_markdown_template: Option<String>,
}

impl Default for ResolvedDownstreamWire {
    fn default() -> Self {
        Self {
            sse_max_frame_length: None,
            strip_encrypted_reasoning: false,
            chat_reasoning_wire: DownstreamChatReasoningWire::Standard,
            chat_think_xml_tag: "think".to_owned(),
            responses_content_to_summary: false,
            responses_search_links: false,
            assistant_images_to_markdown: false,
            extract_markdown_images: false,
            assistant_image_markdown_template: None,
        }
    }
}

impl DownstreamWireFlatOptions {
    /// Lets every option that `later` sets win.
    fn overlay(&mut self, later: Self) {
        let Self {
            sse_max_frame_length,
            strip_encrypted_reasoning,
            chat_reasoning_wire,
            chat_think_xml_tag,
            responses_content_to_summary,
            responses_search_links,
            assistant_images_to_markdown,
            extract_markdown_images,
            assistant_image_markdown_template,
        } = later;
        fn set<T>(held: &mut Option<T>, later: Option<T>) {
            if later.is_some() {
                *held = later;
            }
        }
        set(&mut self.sse_max_frame_length, sse_max_frame_length);
        set(
            &mut self.strip_encrypted_reasoning,
            strip_encrypted_reasoning,
        );
        set(&mut self.chat_reasoning_wire, chat_reasoning_wire);
        set(&mut self.chat_think_xml_tag, chat_think_xml_tag);
        set(
            &mut self.responses_content_to_summary,
            responses_content_to_summary,
        );
        set(&mut self.responses_search_links, responses_search_links);
        set(
            &mut self.assistant_images_to_markdown,
            assistant_images_to_markdown,
        );
        set(&mut self.extract_markdown_images, extract_markdown_images);
        set(
            &mut self.assistant_image_markdown_template,
            assistant_image_markdown_template,
        );
    }

    /// Without the values that mean nothing, which an earlier layer then decides.
    fn meaningful(mut self) -> Self {
        self.sse_max_frame_length = self.sse_max_frame_length.filter(|limit| *limit > 0);
        self.chat_think_xml_tag = self
            .chat_think_xml_tag
            .map(|tag| tag.trim().to_owned())
            .filter(|tag| !tag.is_empty());
        self.assistant_image_markdown_template = self
            .assistant_image_markdown_template
            .filter(|template| !template.is_empty());
        self
    }
}

impl DownstreamWireOptions {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub fn merge_flat(&mut self, options: DownstreamWireFlatOptions) {
        self.options.overlay(options);
    }

    pub fn resolve_layers(
        layers: &[&DownstreamWireOptions],
        model: &str,
    ) -> ResolvedDownstreamWire {
        let mut merged = DownstreamWireFlatOptions::default();
        for layer in layers {
            merged.overlay(layer.options.clone().meaningful());
            let is_meant = |scope: &&ScopedDownstreamWireOverride| {
                let mut patterns = scope.models.iter();
                scope.enabled && patterns.any(|pattern| case_sensitive_glob_match(pattern, model))
            };
            for scope in layer.model_overrides.iter().filter(is_meant) {
                merged.overlay(scope.options.clone().meaningful());
            }
        }
        let default = ResolvedDownstreamWire::default();
        ResolvedDownstreamWire {
            sse_max_frame_length: merged.sse_max_frame_length,
            strip_encrypted_reasoning: merged.strip_encrypted_reasoning == Some(true),
            chat_reasoning_wire: merged
                .chat_reasoning_wire
                .unwrap_or(default.chat_reasoning_wire),
            chat_think_xml_tag: merged
                .chat_think_xml_tag
                .unwrap_or(default.chat_think_xml_tag),
            responses_content_to_summary: merged.responses_content_to_summary == Some(true),
            responses_search_links: merged.responses_search_links == Some(true),
            assistant_images_to_markdown: merged.assistant_images_to_markdown == Some(true),
            extract_markdown_images: merged.extract_markdown_images == Some(true),
            assistant_image_markdown_template: merged.assistant_image_markdown_template,
        }
    }
}

/// The options of a key win over the global ones.
pub fn resolve_client_wire_for_request(
    global: &DownstreamWireOptions,
    auth: &DownstreamWireOptions,
    model: &str,
) -> ResolvedDownstreamWire {
    DownstreamWireOptions::resolve_layers(&[global, auth], model)
}

impl ResolvedDownstreamWire {
    /// What the Chat encoder has to do. Reasoning as text is a rule of its own, see
    /// [`client_rules`](super::output::client_rules).
    pub fn reasoning_copy(&self) -> ReasoningCopy {
        match self.chat_reasoning_wire {
            DownstreamChatReasoningWire::Standard | DownstreamChatReasoningWire::ThinkXml => {
                ReasoningCopy::No
            }
            DownstreamChatReasoningWire::ReasoningContent => ReasoningCopy::Always,
            DownstreamChatReasoningWire::SummaryOnly => ReasoningCopy::WithSummary,
        }
    }
}
