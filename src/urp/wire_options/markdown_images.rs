use crate::urp::{ImageSource, Node, OrdinaryRole};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::borrow::Cow;
use std::fmt::Write;

pub(super) fn append_images_as_markdown<T>(
    output: &mut Vec<T>,
    node_of: fn(&mut T) -> &mut Node,
    wrap: fn(Node) -> T,
    template: Option<&str>,
    strip_images: bool,
) {
    let mut pending = String::new();
    let mut last_text_index = None;
    for (index, entry) in output.iter_mut().enumerate() {
        match node_of(entry) {
            Node::Image {
                role: OrdinaryRole::Assistant,
                source,
                metadata,
                ..
            } => {
                append_image(
                    &mut pending,
                    source,
                    template,
                    strip_images,
                    metadata.image_generation.revised_prompt.as_deref(),
                );
            }
            Node::Text {
                role: OrdinaryRole::Assistant,
                content,
                ..
            } => {
                // Image-only routes append all links to the final text, not the next text.
                if !strip_images && !pending.is_empty() {
                    content.push_str(&pending);
                    pending.clear();
                }
                last_text_index = Some(index);
            }
            _ => {}
        }
    }
    if !pending.is_empty() {
        if let Some(index) = last_text_index {
            if let Node::Text { content, .. } = node_of(&mut output[index]) {
                content.push_str(&pending);
            }
        } else {
            output.push(wrap(Node::assistant_text(pending)));
        }
    }
    if strip_images {
        output.retain_mut(|entry| {
            !matches!(
                node_of(entry),
                Node::Image {
                    role: OrdinaryRole::Assistant,
                    source: ImageSource::Url { .. } | ImageSource::Base64 { .. },
                    ..
                }
            )
        });
    }
}

fn append_image(
    output: &mut String,
    source: &ImageSource,
    template: Option<&str>,
    strip_images: bool,
    revised_prompt: Option<&str>,
) {
    let (url, media_type, data) = match source {
        ImageSource::Url { url, .. } => (url.as_str(), "", ""),
        ImageSource::Base64 { media_type, data } => ("", media_type.as_str(), data.as_str()),
        ImageSource::FileId { .. } => return,
    };
    if let Some(template) = template {
        let src = if matches!(source, ImageSource::Base64 { .. })
            && (template.contains("{{src}}") || template.contains("{{src_urlencoded}}"))
        {
            Cow::Owned(format!("data:{media_type};base64,{data}"))
        } else {
            Cow::Borrowed(url)
        };
        apply_template(output, template, &src, url, media_type, data);
        return;
    }
    if strip_images {
        if let Some(prompt) = revised_prompt.filter(|prompt| !prompt.is_empty()) {
            output.push_str("\n\n");
            output.push_str(prompt);
        }
        output.push_str("\n\n");
    }
    if matches!(source, ImageSource::Base64 { .. }) {
        write!(output, "![image](data:{media_type};base64,{data})").unwrap();
    } else {
        write!(output, "![image]({url})").unwrap();
    }
}

fn apply_template(
    output: &mut String,
    template: &str,
    src: &str,
    url: &str,
    media_type: &str,
    data: &str,
) {
    let mut rendered = Cow::Borrowed(template);
    for (key, value, encode) in [
        ("{{src_urlencoded}}", src, true),
        ("{{url_urlencoded}}", url, true),
        ("{{media_type_urlencoded}}", media_type, true),
        ("{{data_urlencoded}}", data, true),
        ("{{src}}", src, false),
        ("{{url}}", url, false),
        ("{{media_type}}", media_type, false),
        ("{{data}}", data, false),
    ] {
        if rendered.contains(key) {
            let value = if encode {
                Cow::Owned(utf8_percent_encode(value, NON_ALPHANUMERIC).to_string())
            } else {
                Cow::Borrowed(value)
            };
            rendered = Cow::Owned(rendered.replace(key, value.as_ref()));
        }
    }
    output.push_str(&rendered);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::urp::wire_options::{
        DownstreamStreamWireShaper, ResolvedDownstreamWire, shape_response_for_downstream_wire,
    };
    use crate::urp::{DownstreamProtocol, TerminalNode, UrpResponse, UrpStreamEvent};
    use serde_json::json;

    fn image() -> Node {
        let mut metadata = crate::urp::MediaMetadata::default();
        metadata.image_generation.revised_prompt = Some("revised".into());
        Node::Image {
            metadata,
            role: OrdinaryRole::Assistant,
            id: None,
            extra_body: Default::default(),
            source: ImageSource::Base64 {
                media_type: "image/png".into(),
                data: "a+/=".into(),
            },
        }
    }

    #[test]
    fn terminal_template_preserves_announced_image_and_adds_unannounced_text() {
        let wire = ResolvedDownstreamWire {
            assistant_images_to_markdown: true,
            assistant_image_markdown_template: Some(
                "{{src}}|{{media_type_urlencoded}}|{{data_urlencoded}}".into(),
            ),
            ..Default::default()
        };
        let mut shaper =
            DownstreamStreamWireShaper::new(DownstreamProtocol::ChatCompletions, &wire);
        let terminal = UrpStreamEvent::ResponseDone {
            usage: None,
            outcome: None,
            finish_reason: None,
            extra_body: Default::default(),
            output: vec![TerminalNode::streamed(7, image())],
        };
        let UrpStreamEvent::ResponseDone { output, .. } =
            shaper.shape_event(terminal).pop().unwrap()
        else {
            panic!()
        };
        assert_eq!(
            output,
            vec![
                TerminalNode::streamed(7, image()),
                TerminalNode::unannounced(Node::assistant_text(
                    "data:image/png;base64,a+/=|image%2Fpng|a%2B%2F%3D"
                ))
            ]
        );
    }

    #[test]
    fn image_only_route_replaces_supported_sources_and_keeps_file_references() {
        let mut response: UrpResponse =
            serde_json::from_value(json!({"id":"r","model":"m","output":[
                {"type":"image","role":"assistant","source":{"type":"file_id","file_id":"file"}}
            ]}))
            .unwrap();
        let file = response.output[0].clone();
        response.output.push(image());
        let wire = ResolvedDownstreamWire {
            assistant_images_to_markdown: true,
            strip_converted_assistant_images: true,
            ..Default::default()
        };
        shape_response_for_downstream_wire(
            &mut response,
            DownstreamProtocol::ChatCompletions,
            &wire,
        );
        assert_eq!(
            response.output,
            vec![
                file,
                Node::assistant_text("\n\nrevised\n\n![image](data:image/png;base64,a+/=)")
            ]
        );
    }
}
