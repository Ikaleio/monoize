use crate::urp::{ImageSource, Node, OrdinaryRole};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::borrow::Cow;
use std::fmt::Write;

pub(super) fn take_images_as_markdown<T>(
    output: &mut Vec<T>,
    node_of: fn(&mut T) -> &mut Node,
    template: Option<&str>,
) -> String {
    let mut markdown = String::new();
    output.retain_mut(|entry| {
        let Node::Image {
            role: OrdinaryRole::Assistant,
            source,
            metadata,
            ..
        } = node_of(entry)
        else {
            return true;
        };
        !append_image(
            &mut markdown,
            source,
            template,
            metadata.image_generation.revised_prompt.as_deref(),
        )
    });
    markdown
}

fn append_image(
    output: &mut String,
    source: &ImageSource,
    template: Option<&str>,
    revised_prompt: Option<&str>,
) -> bool {
    let (url, media_type, data) = match source {
        ImageSource::Url { url, .. } => (url.as_str(), "", ""),
        ImageSource::Base64 { media_type, data } => ("", media_type.as_str(), data.as_str()),
        ImageSource::FileId { .. } => return false,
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
        return true;
    }
    if let Some(prompt) = revised_prompt.filter(|prompt| !prompt.is_empty()) {
        output.push_str("\n\n");
        output.push_str(prompt);
    }
    output.push_str("\n\n");
    if matches!(source, ImageSource::Base64 { .. }) {
        write!(output, "![image](data:{media_type};base64,{data})").unwrap();
    } else {
        write!(output, "![image]({url})").unwrap();
    }
    true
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
    use crate::urp::{DownstreamProtocol, NodeHeader, TerminalNode, UrpResponse, UrpStreamEvent};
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
    fn streaming_markdown_withholds_native_image_and_adds_unannounced_text() {
        let wire = ResolvedDownstreamWire {
            assistant_images_to_markdown: true,
            assistant_image_markdown_template: Some(
                "{{src}}|{{media_type_urlencoded}}|{{data_urlencoded}}".into(),
            ),
            ..Default::default()
        };
        let mut shaper =
            DownstreamStreamWireShaper::new(DownstreamProtocol::ChatCompletions, &wire);
        let start = UrpStreamEvent::NodeStart {
            node_index: 7,
            header: NodeHeader::Image {
                role: OrdinaryRole::Assistant,
                metadata: Default::default(),
                id: None,
            },
            extra_body: Default::default(),
        };
        assert!(shaper.shape_event(start).is_empty());
        let done = UrpStreamEvent::NodeDone {
            node_index: 7,
            node: image(),
            usage: None,
            extra_body: Default::default(),
        };
        assert!(shaper.shape_event(done).is_empty());
        let terminal = UrpStreamEvent::ResponseDone {
            usage: None,
            outcome: None,
            finish_reason: None,
            extra_body: Default::default(),
            output: vec![
                TerminalNode::streamed(4, Node::assistant_text("answer")),
                TerminalNode::streamed(7, image()),
            ],
        };
        let UrpStreamEvent::ResponseDone { output, .. } =
            shaper.shape_event(terminal).pop().unwrap()
        else {
            panic!()
        };
        assert_eq!(
            output,
            vec![
                TerminalNode::streamed(4, Node::assistant_text("answer")),
                TerminalNode::unannounced(Node::assistant_text(
                    "data:image/png;base64,a+/=|image%2Fpng|a%2B%2F%3D"
                ))
            ]
        );
    }

    #[test]
    fn markdown_replaces_supported_sources_and_keeps_file_references() {
        let mut response: UrpResponse =
            serde_json::from_value(json!({"id":"r","model":"m","output":[
                {"type":"image","role":"assistant","source":{"type":"file_id","file_id":"file"}}
            ]}))
            .unwrap();
        let file = response.output[0].clone();
        response.output.push(image());
        let wire = ResolvedDownstreamWire {
            assistant_images_to_markdown: true,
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
