use super::{custom_tools, markdown_images, think_xml, tool_aliases};
use crate::urp::capabilities::ResolvedModelCapabilities;
use crate::urp::{UrpResponse, UrpStreamEvent};
use std::collections::BTreeMap;

pub fn normalize_response_for_capabilities(
    resp: &mut UrpResponse,
    caps: &ResolvedModelCapabilities,
) {
    // The lowering selector uses client names, so undo upstream aliases first.
    if let Some(aliases) = &caps.tool_name_aliases {
        tool_aliases::apply_response_reverse(resp, aliases);
    }
    if let Some(lowering) = &caps.custom_tools_lowering {
        custom_tools::apply_response(resp, lowering);
    }
    if let Some(tag) = caps.chat_think_xml_tag.as_deref() {
        think_xml::apply_response(resp, tag);
    }
    if caps.extract_markdown_images {
        markdown_images::apply_response(resp);
    }
}

pub struct CapabilityStreamNormalizer {
    reverse_aliases: Option<BTreeMap<String, String>>,
    custom_tools: Option<custom_tools::StreamState>,
    think_xml: Option<think_xml::DecodeState>,
    markdown_images: Option<markdown_images::StreamState>,
}

impl CapabilityStreamNormalizer {
    pub fn new(caps: &ResolvedModelCapabilities) -> Self {
        Self {
            reverse_aliases: caps
                .tool_name_aliases
                .as_ref()
                .map(tool_aliases::reverse_map),
            custom_tools: caps
                .custom_tools_lowering
                .as_ref()
                .filter(|lowering| !lowering.names.as_ref().is_some_and(Vec::is_empty))
                .cloned()
                .map(custom_tools::StreamState::new),
            think_xml: caps
                .chat_think_xml_tag
                .as_deref()
                .map(think_xml::DecodeState::new),
            markdown_images: caps
                .extract_markdown_images
                .then(markdown_images::StreamState::default),
        }
    }

    pub fn has_work(&self) -> bool {
        self.reverse_aliases.is_some()
            || self.custom_tools.is_some()
            || self.think_xml.is_some()
            || self.markdown_images.is_some()
    }

    pub fn normalize_event(&mut self, mut event: UrpStreamEvent) -> Vec<UrpStreamEvent> {
        if let Some(aliases) = &self.reverse_aliases {
            tool_aliases::apply_stream(&mut event, aliases);
        }
        if let Some(tools) = &mut self.custom_tools
            && !tools.keep_event(&mut event)
        {
            return Vec::new();
        }
        if let Some(xml) = &mut self.think_xml {
            let events = xml.normalize_event(event);
            let Some(images) = &mut self.markdown_images else {
                return events;
            };
            let mut emitted = Vec::with_capacity(events.len());
            for event in events {
                images.normalize_event(event, &mut emitted);
            }
            return emitted;
        }
        if let Some(images) = &mut self.markdown_images {
            let mut emitted = Vec::new();
            images.normalize_event(event, &mut emitted);
            return emitted;
        }
        vec![event]
    }
}
