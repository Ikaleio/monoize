use super::validate::{
    check_position, check_resource, check_url, document_prefix, expanded_document_parts, file,
    image,
};
use super::{
    MediaError, MediaTarget, is_audio_mime, mime_essence, responses_audio_format, validate_base64,
};
use crate::urp::{
    AudioSource, CHAT_MESSAGE_AUDIO_EXTRA_KEY, FileSource, ImageSource, MediaMetadata, Node,
    OrdinaryRole, ProviderProtocol, ToolResultContent, UrpRequest,
};
use serde_json::Value;
use std::collections::HashMap;

pub fn prepare_tool_result_content(
    content: &[ToolResultContent],
    target: impl Into<MediaTarget>,
) -> Result<Vec<ToolResultContent>, MediaError> {
    let target = target.into();
    let protocol = target.protocol();
    let text_only_chat = protocol == ProviderProtocol::ChatCompletion && !target.openrouter_chat();
    let mut result = Vec::new();
    for part in content {
        let mut part = part.clone();
        match &mut part {
            ToolResultContent::Image {
                source, metadata, ..
            } => {
                check_position(
                    image(source, metadata, protocol, true),
                    text_only_chat.then_some(
                        "Chat tool results support text only; image content cannot be discarded.",
                    ),
                )?;
            }
            ToolResultContent::File {
                source: FileSource::Base64 { media_type, data },
                metadata,
                extra_body,
            } if protocol == ProviderProtocol::Responses
                && extra_body
                    .get(crate::urp::RESPONSES_CONTENT_PART_SHAPE_KEY)
                    .and_then(Value::as_str)
                    == Some("input_audio") =>
            {
                metadata.resource = None;
                validate_base64(data)?;
                media_type.make_ascii_lowercase();
                if responses_audio_format(media_type).is_none() {
                    return Err(MediaError::capability(
                        "Responses requires WAV, MP3, M4A, WebM, Ogg, or PCM with a sample rate of 8000–48000 Hz.",
                    ));
                }
            }
            ToolResultContent::File {
                source, metadata, ..
            } => {
                file(source, metadata, protocol, true, target.openrouter_chat())?;
                if protocol != ProviderProtocol::Messages {
                    result.extend(document_prefix(metadata));
                    metadata.document_title = None;
                    metadata.document_context = None;
                }
                if matches!(source, FileSource::Text { .. } | FileSource::Content { .. })
                    && protocol != ProviderProtocol::Messages
                {
                    let parts = expanded_document_parts(source, metadata)?;
                    result.extend(prepare_tool_result_content(&parts, target)?);
                    continue;
                }
                if text_only_chat {
                    return Err(MediaError::capability(
                        "Chat tool results support text only; file content cannot be discarded.",
                    ));
                }
            }
            _ => {}
        }
        result.push(part);
    }
    Ok(result)
}

fn prepare_image_node(
    source: &mut ImageSource,
    metadata: &mut MediaMetadata,
    role: OrdinaryRole,
    target: MediaTarget,
) -> Result<(), MediaError> {
    let protocol = target.protocol();
    if matches!(target, MediaTarget::GeminiResponse)
        && role == OrdinaryRole::Assistant
        && metadata.generated_image
        && let ImageSource::Base64 { media_type, data } = source
        && media_type == "image/jxl"
    {
        metadata.resource = None;
        return validate_base64(data).map_err(MediaError::Invalid);
    }
    let unsupported = match (protocol, role) {
        (ProviderProtocol::Messages, OrdinaryRole::System | OrdinaryRole::Developer) => {
            Some("Messages system content supports text only; images cannot be discarded.")
        }
        (ProviderProtocol::ChatCompletion, role)
            if role != OrdinaryRole::User
                && !(role == OrdinaryRole::Assistant && metadata.generated_image) =>
        {
            Some("Chat image content is supported only in user messages.")
        }
        _ => None,
    };
    check_position(image(source, metadata, protocol, false), unsupported)?;
    if metadata.image_mask {
        crate::urp::image_generation::mask::prepare(source, metadata, protocol)?;
    }
    Ok(())
}

/// Prepares a `Node::File`. Returns `Ok(true)` if the file was expanded into
/// replacement nodes pushed onto `result`, or `Ok(false)` to keep the node itself.
fn prepare_file_node(
    source: &mut FileSource,
    metadata: &mut MediaMetadata,
    role: OrdinaryRole,
    id: &Option<String>,
    target: MediaTarget,
    result: &mut Vec<Node>,
) -> Result<bool, MediaError> {
    let protocol = target.protocol();
    let unsupported = (protocol == ProviderProtocol::Messages
        && matches!(role, OrdinaryRole::System | OrdinaryRole::Developer))
    .then_some("Messages system content supports text only; documents cannot be discarded.");
    check_position(
        file(source, metadata, protocol, false, target.openrouter_chat()),
        unsupported,
    )?;
    if protocol != ProviderProtocol::Messages {
        if let Some(ToolResultContent::Text {
            text, extra_body, ..
        }) = document_prefix(metadata)
        {
            result.push(Node::Text {
                logprobs: None,
                id: None,
                role,
                content: text,
                citations: vec![],
                phase: None,
                signature: None,
                extra_body,
                cache_breakpoint: None,
            });
        }
        metadata.document_title = None;
        metadata.document_context = None;
    }
    if matches!(source, FileSource::Text { .. } | FileSource::Content { .. })
        && protocol != ProviderProtocol::Messages
    {
        let expanded: Vec<Node> = expanded_document_parts(source, metadata)?
            .into_iter()
            .map(|part| match part {
                ToolResultContent::Text {
                    text,
                    mut extra_body,
                    cache_breakpoint,
                } => Node::Text {
                    logprobs: None,
                    id: id.clone(),
                    role,
                    content: text,
                    citations: crate::urp::citations::decode(
                        extra_body
                            .remove("citations")
                            .and_then(|value| value.as_array().cloned())
                            .unwrap_or_default(),
                        ProviderProtocol::Messages,
                    ),
                    phase: None,
                    signature: None,
                    extra_body,
                    cache_breakpoint,
                },
                ToolResultContent::Image {
                    source,
                    metadata,
                    extra_body,
                } => Node::Image {
                    id: id.clone(),
                    role,
                    source,
                    metadata,
                    extra_body,
                },
                _ => unreachable!(),
            })
            .collect();
        result.extend(prepare_nodes(&expanded, target)?);
        return Ok(true);
    }
    if protocol == ProviderProtocol::ChatCompletion && role != OrdinaryRole::User {
        return Err(MediaError::capability(
            "Chat file content is supported only in user messages.",
        ));
    }
    Ok(false)
}

fn prepare_audio_node(
    source: &mut AudioSource,
    metadata: &mut MediaMetadata,
    role: OrdinaryRole,
    extra_body: &HashMap<String, Value>,
    protocol: ProviderProtocol,
) -> Result<(), MediaError> {
    if matches!(source, AudioSource::Base64 { .. }) {
        metadata.resource = None;
    }
    check_resource(metadata, protocol)?;
    let wrong_chat_role =
        protocol == ProviderProtocol::ChatCompletion && role != OrdinaryRole::User;
    if wrong_chat_role
        && role == OrdinaryRole::Assistant
        && metadata.reference_id.is_some()
        && (metadata.generated_audio || extra_body.contains_key(CHAT_MESSAGE_AUDIO_EXTRA_KEY))
    {
        return Ok(());
    }
    let unsupported = if wrong_chat_role {
        Some("Chat audio requires a user input or a native assistant audio reference.")
    } else if protocol == ProviderProtocol::Responses && role != OrdinaryRole::User {
        Some("Responses audio input requires a user message.")
    } else if protocol == ProviderProtocol::Messages {
        Some("Messages has no supported audio input carrier.")
    } else {
        None
    };
    match source {
        AudioSource::Url { url } => {
            check_position(check_url(url, metadata, protocol), unsupported)?;
            if protocol == ProviderProtocol::Responses {
                return Err(MediaError::capability(
                    "Responses audio input requires inline bytes, not a remote URL.",
                ));
            }
            if protocol == ProviderProtocol::ChatCompletion {
                return Err(MediaError::capability(
                    "Chat audio input requires inline WAV or MP3 bytes.",
                ));
            }
        }
        AudioSource::Base64 { media_type, data } => {
            validate_base64(data)?;
            let mime = mime_essence(media_type);
            let compat_alias = matches!(mime.as_str(), "video/audio/s16le" | "video/audio/wav");
            if mime == "audio/unknown"
                || !is_audio_mime(&mime)
                || (!compat_alias && media_type.parse::<mime::Mime>().is_err())
            {
                return Err(
                    "Audio format is unknown. Supply the actual format before conversion.".into(),
                );
            }
            if let Some(message) = unsupported {
                return Err(MediaError::capability(message));
            }
            if protocol == ProviderProtocol::Responses {
                media_type.make_ascii_lowercase();
                if responses_audio_format(media_type).is_none() {
                    return Err(MediaError::capability(
                        "Responses requires WAV, MP3, M4A, WebM, Ogg, or PCM with a sample rate of 8000–48000 Hz.",
                    ));
                }
            } else if protocol == ProviderProtocol::ChatCompletion {
                *media_type = match mime.as_str() {
                    "audio/wav" | "audio/x-wav" | "video/audio/wav" => "audio/wav".into(),
                    "audio/mpeg" | "audio/mp3" => "audio/mpeg".into(),
                    _ => {
                        return Err(MediaError::capability(
                            "Chat audio input supports WAV or MP3 bytes.",
                        ));
                    }
                };
            }
        }
    }
    Ok(())
}

pub fn prepare_nodes(
    nodes: &[Node],
    target: impl Into<MediaTarget>,
) -> Result<Vec<Node>, MediaError> {
    prepare_nodes_owned(nodes.to_vec(), target)
}

pub fn prepare_nodes_owned(
    nodes: Vec<Node>,
    target: impl Into<MediaTarget>,
) -> Result<Vec<Node>, MediaError> {
    let target = target.into();
    let protocol = target.protocol();
    let mut result = Vec::with_capacity(nodes.len());
    for mut node in nodes {
        match &mut node {
            Node::Image {
                source,
                metadata,
                role,
                ..
            } => prepare_image_node(source, metadata, *role, target)?,
            Node::File {
                source,
                metadata,
                role,
                id,
                ..
            } => {
                if prepare_file_node(source, metadata, *role, id, target, &mut result)? {
                    continue;
                }
            }
            Node::Audio {
                source,
                metadata,
                role,
                extra_body,
                ..
            } => prepare_audio_node(source, metadata, *role, extra_body, protocol)?,
            Node::ToolResult { content, .. } => {
                *content = prepare_tool_result_content(content, target)?
            }
            _ => {}
        }
        result.push(node);
    }
    Ok(result)
}

pub fn prepare_request_in_place(
    request: &mut UrpRequest,
    target: impl Into<MediaTarget>,
) -> Result<(), MediaError> {
    let target = target.into();
    validate_image_markup(&request.input, target.protocol())?;
    let nodes = std::mem::take(&mut request.input);
    request.input = prepare_nodes_owned(nodes, target)?;
    if matches!(
        target.protocol(),
        ProviderProtocol::OpenaiImage | ProviderProtocol::Responses
    ) && request
        .input
        .iter()
        .any(|n| matches!(n, Node::Image { metadata, .. } if metadata.image_mask))
        && let Some(base) = request
            .input
            .iter()
            .position(|n| matches!(n, Node::Image {role: OrdinaryRole::User, metadata, ..} if metadata.base_image))
        && let Some(first) = request.input[..base]
            .iter()
            .position(|n| matches!(n, Node::Image {role: OrdinaryRole::User, metadata, ..} if !metadata.image_mask))
    {
        request.input[first..=base].rotate_right(1);
    }
    Ok(())
}

pub fn prepare_request(
    request: &UrpRequest,
    target: impl Into<MediaTarget>,
) -> Result<UrpRequest, MediaError> {
    let mut cloned = request.clone();
    prepare_request_in_place(&mut cloned, target)?;
    Ok(cloned)
}

pub(crate) fn validate_image_markup(
    nodes: &[Node],
    target: ProviderProtocol,
) -> Result<(), MediaError> {
    if target != ProviderProtocol::OpenaiImage
        && let Some((source, metadata)) = nodes.iter().find_map(|node| match node {
            Node::Image {
                source, metadata, ..
            } if metadata.image_markup => Some((source, metadata)),
            _ => None,
        })
    {
        check_position(
            image(&mut source.clone(), &mut metadata.clone(), target, false),
            Some("markup-guided edits require an OpenAI Images upstream"),
        )?;
    }
    Ok(())
}
