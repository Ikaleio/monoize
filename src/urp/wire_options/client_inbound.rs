use super::{DownstreamChatReasoningWire, ResolvedDownstreamWire};
use crate::urp::citations::{TextSpan, rebase_citation};
use crate::urp::compat::markdown_images::{StreamSegment, split_stream_segments};
use crate::urp::compat::think_xml::extract_text_and_reasoning;
use crate::urp::{
    CLIENT_MARKDOWN_IMAGE_EXTRA_KEY, InstructionsFormat, Node, OrdinaryRole,
    RESPONSES_INSTRUCTION_NODE_EXTRA_KEY, ToolResultContent, UrpRequest,
};

pub(crate) fn normalize_request_for_client_wire(
    req: &mut UrpRequest,
    wire: &ResolvedDownstreamWire,
) {
    // Split reasoning first: Markdown inside a thought is not an input image.
    if wire.chat_reasoning_wire == DownstreamChatReasoningWire::ThinkXml {
        let tag = &wire.chat_think_xml_tag;
        let mut delimiters = None;
        expand_parts(&mut req.input, |node| {
            let Node::Text {
                role: OrdinaryRole::Assistant,
                content,
                phase,
                citations,
                ..
            } = node
            else {
                return None;
            };
            if !content.contains('<') {
                return None;
            }
            let (open, close) =
                delimiters.get_or_insert_with(|| (format!("<{tag}>"), format!("</{tag}>")));
            if !content.contains(open.as_str()) {
                return None;
            }
            let mut parts = extract_text_and_reasoning(
                content,
                phase.take(),
                std::mem::take(citations),
                open,
                close,
            );
            preserve_text_boundaries(node, &mut parts);
            Some(parts)
        });
    }
    let all = wire.extract_markdown_images;
    if !all && !wire.assistant_images_to_markdown {
        return;
    }
    expand_parts(&mut req.input, |node| match node {
        Node::ToolResult { content, .. } if all => {
            expand_parts(content, split_tool_text);
            None
        }
        Node::Text { role, .. } if all || *role == OrdinaryRole::Assistant => {
            split_message_text(node, all)
        }
        _ => None,
    });
    if req.instructions_format == Some(InstructionsFormat::Text)
        && req
            .input
            .iter()
            .take_while(|node| node.is_responses_instruction())
            .any(|node| matches!(node, Node::Image { .. }))
    {
        req.instructions_format = Some(InstructionsFormat::Items);
    }
}

// Keep the original allocation for histories without a single matching part.
fn expand_parts<T>(parts: &mut Vec<T>, mut split: impl FnMut(&mut T) -> Option<Vec<T>>) {
    let Some((index, first)) = parts
        .iter_mut()
        .enumerate()
        .find_map(|(index, part)| split(part).map(|expanded| (index, expanded)))
    else {
        return;
    };
    let mut output = Vec::with_capacity(parts.len() - 1 + first.len());
    let mut input = parts.drain(..);
    output.extend(input.by_ref().take(index));
    output.extend(first);
    for mut part in input.skip(1) {
        if let Some(expanded) = split(&mut part) {
            output.extend(expanded);
        } else {
            output.push(part);
        }
    }
    *parts = output;
}

fn image_parts(text: &str, allow_http: bool) -> Option<Vec<StreamSegment>> {
    if !text.contains("![") || (!allow_http && !text.contains("](data:image/")) {
        return None;
    }
    let allow_url: fn(&str) -> bool = if allow_http {
        |url| url.starts_with("https://") || url.starts_with("http://")
    } else {
        |_| false
    };
    let (parts, _) = split_stream_segments(text, true, allow_url);
    parts
        .iter()
        .any(|part| matches!(part, StreamSegment::Image(_)))
        .then_some(parts)
}

fn split_message_text(node: &mut Node, allow_http: bool) -> Option<Vec<Node>> {
    let Node::Text {
        role,
        content,
        phase,
        citations,
        ..
    } = node
    else {
        return None;
    };
    let parts = image_parts(content, allow_http)?;
    let mut output = Vec::with_capacity(parts.len());
    let mut spans = Vec::new();
    for part in parts {
        match part {
            StreamSegment::Image(source) => {
                let mut extra_body = std::collections::HashMap::new();
                if *role == OrdinaryRole::Assistant {
                    extra_body.insert(
                        CLIENT_MARKDOWN_IMAGE_EXTRA_KEY.to_string(),
                        serde_json::Value::Bool(true),
                    );
                }
                output.push(Node::Image {
                    role: *role,
                    source,
                    id: None,
                    metadata: Default::default(),
                    extra_body,
                });
            }
            StreamSegment::Text {
                content: text,
                source_start,
            } => {
                if !citations.is_empty() {
                    let source_start = content[..source_start].chars().count() as u64;
                    spans.push(TextSpan {
                        group: output.len() as u32,
                        source_start,
                        source_end: source_start + text.chars().count() as u64,
                        out_start: 0,
                    });
                }
                output.push(Node::Text {
                    role: *role,
                    content: text,
                    phase: phase.clone(),
                    id: None,
                    logprobs: None,
                    signature: None,
                    citations: Vec::new(),
                    cache_breakpoint: None,
                    extra_body: Default::default(),
                });
            }
        }
    }
    for mut citation in citations.drain(..) {
        if let Some(group) = rebase_citation(&mut citation, &spans)
            && let Node::Text { citations, .. } = &mut output[group as usize]
        {
            citations.push(citation);
        }
    }
    preserve_text_boundaries(node, &mut output);
    Some(output)
}

fn preserve_text_boundaries(original: &mut Node, output: &mut [Node]) {
    let Some((first, rest)) = output.split_first_mut() else {
        return;
    };
    if original.is_responses_instruction() {
        for node in rest {
            node.extra_body_mut().insert(
                RESPONSES_INSTRUCTION_NODE_EXTRA_KEY.into(),
                serde_json::Value::Bool(true),
            );
        }
    }
    if let Node::Text {
        id,
        extra_body,
        cache_breakpoint,
        ..
    } = original
    {
        first.set_id(id.take());
        *first.extra_body_mut() = std::mem::take(extra_body);
        if cache_breakpoint.is_some()
            && let Some(slot) = output.iter_mut().rev().find_map(Node::cache_breakpoint_mut)
        {
            *slot = cache_breakpoint.take();
        }
    }
}

fn split_tool_text(part: &mut ToolResultContent) -> Option<Vec<ToolResultContent>> {
    let ToolResultContent::Text {
        text,
        cache_breakpoint,
        extra_body,
    } = part
    else {
        return None;
    };
    let mut output: Vec<_> = image_parts(text, true)?
        .into_iter()
        .map(|part| match part {
            StreamSegment::Image(source) => ToolResultContent::Image {
                source,
                metadata: Default::default(),
                extra_body: Default::default(),
            },
            StreamSegment::Text { content, .. } => ToolResultContent::Text {
                text: content,
                cache_breakpoint: None,
                extra_body: Default::default(),
            },
        })
        .collect();
    *output[0].extra_body_mut() = std::mem::take(extra_body);
    if let Some(slot) = output
        .last_mut()
        .and_then(ToolResultContent::cache_breakpoint_mut)
    {
        *slot = cache_breakpoint.take();
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::urp::ImageSource;
    use serde_json::json;

    #[test]
    fn explicit_extraction_keeps_roles_tool_order_and_instruction_lifetime() {
        let mut req = UrpRequest::empty_with_model("m".into(), None);
        let roles = [
            OrdinaryRole::Developer,
            OrdinaryRole::System,
            OrdinaryRole::User,
            OrdinaryRole::Assistant,
        ];
        for role in roles {
            req.input
                .push(Node::text(role, "a![x](https://example.org/image)b"));
        }
        req.instructions_format = Some(InstructionsFormat::Text);
        req.input[0]
            .extra_body_mut()
            .insert(RESPONSES_INSTRUCTION_NODE_EXTRA_KEY.into(), json!(true));
        req.input.push(
            serde_json::from_value(json!({
                "type":"tool_result", "tool_type":"function", "call_id":"call", "is_error":false,
                "content":[{"type":"text","text":"![x](data:image/png;base64,YQ==)tail"}]
            }))
            .unwrap(),
        );
        let wire = ResolvedDownstreamWire {
            extract_markdown_images: true,
            ..Default::default()
        };
        normalize_request_for_client_wire(&mut req, &wire);
        assert_eq!(req.instructions_format, Some(InstructionsFormat::Items));
        assert!(req.input[..3].iter().all(Node::is_responses_instruction));
        assert!(!req.input[3].is_responses_instruction());
        for (i, role) in roles.into_iter().enumerate() {
            let group = &req.input[i * 3..i * 3 + 3];
            assert!(matches!(&group[0], Node::Text { content, .. } if content == "a"));
            assert!(matches!(&group[1], Node::Image { role: actual, .. } if *actual == role));
            assert!(matches!(&group[2], Node::Text { content, .. } if content == "b"));
        }
        let Node::ToolResult { content, .. } = req.input.last().unwrap() else {
            panic!()
        };
        assert!(matches!(&content[..], [
            ToolResultContent::Image { source: ImageSource::Base64 { data, .. }, .. },
            ToolResultContent::Text { text, .. }
        ] if data == "YQ==" && text == "tail"));
    }

    #[test]
    fn assistant_roundtrip_leaves_user_remote_markdown_and_standard_think_untouched() {
        let mut req = UrpRequest::empty_with_model("m".into(), None);
        req.input.push(Node::assistant_text(
            "literal <think>example</think> stays text",
        ));
        normalize_request_for_client_wire(&mut req, &ResolvedDownstreamWire::default());
        assert_eq!(
            req.input,
            vec![Node::assistant_text(
                "literal <think>example</think> stays text"
            )]
        );

        req.input.clear();
        let text = "<plan>![x](https://hidden)</plan>![y](https://example.org)![z](data:image/png;base64,YQ==)";
        req.input.push(Node::text(OrdinaryRole::User, text));
        req.input.push(Node::assistant_text(text));
        let wire = ResolvedDownstreamWire {
            assistant_images_to_markdown: true,
            chat_reasoning_wire: DownstreamChatReasoningWire::ThinkXml,
            chat_think_xml_tag: "plan".into(),
            ..Default::default()
        };
        normalize_request_for_client_wire(&mut req, &wire);
        assert_eq!(req.input[0], Node::text(OrdinaryRole::User, text));
        assert!(
            matches!(&req.input[1], Node::Reasoning { content: Some(s), .. } if s == "![x](https://hidden)")
        );
        assert_eq!(
            req.input[2],
            Node::assistant_text("![y](https://example.org)")
        );
        assert!(matches!(
            &req.input[3],
            Node::Image {
                role: OrdinaryRole::Assistant,
                ..
            }
        ));
    }
}
