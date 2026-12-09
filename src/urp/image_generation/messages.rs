use crate::urp::{ImageSource, MediaMetadata, Node, OrdinaryRole};
use std::io::{self, Read};

/// Messages carries generated images as individual Markdown text blocks. The image ID
/// links the block to its signature when the client resends the assistant turn.
pub(crate) fn render(node: &Node) -> Option<String> {
    let Node::Image {
        id: Some(id),
        role: OrdinaryRole::Assistant,
        source,
        metadata,
        ..
    } = node
    else {
        return None;
    };
    if !metadata.generated_image {
        return None;
    }
    let label = if metadata.thought == Some(true) {
        "Thought image"
    } else {
        "Generated image"
    };
    match source {
        ImageSource::Base64 { media_type, data } => {
            Some(format!("![{label} {id}](data:{media_type};base64,{data})"))
        }
        ImageSource::Url { url, .. } => {
            let mime = metadata.media_type.as_deref().unwrap_or("image/png");
            Some(format!("![{label} {id} {mime}]({url})"))
        }
        ImageSource::FileId { .. } => None,
    }
}

pub(crate) fn restore(node: &mut Node) -> io::Result<()> {
    let Node::Text {
        role: OrdinaryRole::Assistant,
        content,
        ..
    } = node
    else {
        return Ok(());
    };
    if !content.starts_with("![") && !crate::payload::has_large_text(content) {
        return Ok(());
    }
    let mut prefix = Vec::new();
    crate::payload::text_reader(content)?
        .take(256)
        .read_to_end(&mut prefix)?;
    let Ok(prefix) = std::str::from_utf8(&prefix) else {
        return Ok(());
    };
    let (rest, thought) = if let Some(rest) = prefix.strip_prefix("![Generated image ") {
        (rest, None)
    } else if let Some(rest) = prefix.strip_prefix("![Thought image ") {
        (rest, Some(true))
    } else {
        return Ok(());
    };
    let Some((identity, url_prefix)) = rest.split_once("](") else {
        return Ok(());
    };
    let (id, mime) = identity
        .split_once(' ')
        .map_or((identity, None), |(id, mime)| (id, Some(mime)));
    if !id
        .strip_prefix("ig_")
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Ok(());
    }
    let start = prefix.len() - url_prefix.len();
    let (source, media_type) = if let Some((mime, _)) =
        crate::urp::media::parse_data_url(url_prefix)
    {
        if !mime.starts_with("image/") {
            return Ok(());
        }
        let header = start + url_prefix.find(',').expect("data URL has a comma") + 1;
        let Some(len) = crate::payload::text_len(content).checked_sub(header + 1) else {
            return Ok(());
        };
        let data = if crate::payload::has_large_text(content) {
            let mut reader = crate::payload::text_reader(content)?;
            io::copy(&mut reader.by_ref().take(header as u64), &mut io::sink())?;
            let data = crate::payload::spool_utf8(reader.by_ref().take(len as u64))?;
            let mut end = [0];
            reader.read_exact(&mut end)?;
            if end[0] != b')' {
                return Ok(());
            }
            data
        } else {
            let Some(data) = content[header..].strip_suffix(')') else {
                return Ok(());
            };
            data.to_owned()
        };
        (
            ImageSource::Base64 {
                media_type: mime.into(),
                data,
            },
            None,
        )
    } else {
        let Some(url) = content.get(start..).and_then(|s| s.strip_suffix(')')) else {
            return Ok(());
        };
        if !(url.starts_with("https://") || url.starts_with("http://") || url.starts_with("gs://"))
        {
            return Ok(());
        }
        (
            ImageSource::Url {
                url: url.into(),
                detail: None,
            },
            mime.map(str::to_owned),
        )
    };
    let resource = match &source {
        ImageSource::Url { url, .. } => crate::urp::media::resource_for_url(url),
        _ => None,
    };
    *node = Node::Image {
        id: Some(id.into()),
        role: OrdinaryRole::Assistant,
        source,
        metadata: MediaMetadata {
            generated_image: true,
            resource,
            thought,
            media_type,
            ..Default::default()
        },
        extra_body: Default::default(),
    };
    Ok(())
}
