//! Media a Chat stream can carry (MT41-MT46): generated audio only as native `message.audio`.

use crate::urp::encode::openai_chat::validate_response_nodes;
use crate::urp::{
    AudioSource, CHAT_MESSAGE_AUDIO_EXTRA_KEY, MediaMetadata, NodeDelta, NodeHeader, OrdinaryRole,
    UrpStreamEvent,
};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Whether `extra_body` selects the native assistant `message.audio` shape.
pub(super) fn is_message_audio(extra_body: &HashMap<String, Value>) -> bool {
    extra_body
        .get(CHAT_MESSAGE_AUDIO_EXTRA_KEY)
        .and_then(Value::as_bool)
        == Some(true)
}

/// The emitted part of one native `message.audio` object.
#[derive(Default)]
pub(super) struct AudioProgress {
    data: String,
    transcript: String,
    /// Header identity, emitted with the first fragment that lacks its own.
    header_id: Option<String>,
    header_expires_at: Option<i64>,
    id_sent: bool,
    expires_at_sent: bool,
}

impl AudioProgress {
    pub(super) fn new(header: &MediaMetadata) -> Self {
        Self {
            header_id: header.reference_id.clone(),
            header_expires_at: header.expires_at,
            ..Default::default()
        }
    }

    /// The `message.audio` members not emitted yet. A `complete` payload repeats the emitted
    /// prefix and contributes only its suffix; a diverged payload cannot be retracted.
    pub(super) fn unsent(
        &mut self,
        data: &str,
        transcript: Option<&str>,
        id: Option<&str>,
        expires_at: Option<i64>,
        complete: bool,
    ) -> Map<String, Value> {
        let mut audio = Map::new();
        for (key, sent, value) in [
            ("data", &mut self.data, Some(data)),
            ("transcript", &mut self.transcript, transcript),
        ] {
            let value = match value {
                Some(value) if complete => value.strip_prefix(sent.as_str()),
                value => value,
            };
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                sent.push_str(value);
                audio.insert(key.to_owned(), Value::String(value.to_owned()));
            }
        }
        let fallback_id = (!complete).then_some(self.header_id.as_deref()).flatten();
        if !self.id_sent
            && let Some(id) = id.or(fallback_id)
        {
            audio.insert("id".to_owned(), Value::String(id.to_owned()));
            self.id_sent = true;
        }
        let fallback_expires_at = (!complete).then_some(self.header_expires_at).flatten();
        if !self.expires_at_sent
            && let Some(expires_at) = expires_at.or(fallback_expires_at)
        {
            audio.insert("expires_at".to_owned(), Value::from(expires_at));
            self.expires_at_sent = true;
        }
        audio
    }
}

/// The media error of an event the Chat stream cannot represent. `message_audio` tells whether
/// the node of an audio fragment opened as native `message.audio`.
pub(super) fn validate_event(
    event: &UrpStreamEvent,
    message_audio: bool,
    generated_image: bool,
) -> Result<(), String> {
    match event {
        UrpStreamEvent::NodeStart {
            header:
                NodeHeader::Image {
                    metadata,
                    role: OrdinaryRole::Assistant,
                    ..
                },
            ..
        } if metadata.generated_image => Ok(()),
        UrpStreamEvent::NodeDelta {
            delta: NodeDelta::Image { .. },
            ..
        } if generated_image => Ok(()),
        UrpStreamEvent::NodeStart {
            header: NodeHeader::ProviderItem { item_type, .. },
            ..
        } if matches!(
            item_type.as_str(),
            "input_image"
                | "output_image"
                | "image_url"
                | "input_file"
                | "output_file"
                | "file"
                | "input_audio"
        ) =>
        {
            Err("Native response content cannot contain input-only media items".into())
        }
        UrpStreamEvent::NodeStart {
            header:
                NodeHeader::Audio {
                    metadata,
                    role: OrdinaryRole::Assistant,
                    ..
                },
            extra_body,
            ..
        } if metadata.generated_audio || is_message_audio(extra_body) => Ok(()),
        UrpStreamEvent::NodeDelta {
            delta: NodeDelta::Audio { .. },
            ..
        } if !message_audio => {
            Err("Chat audio fragments require a native message.audio lifecycle".into())
        }
        UrpStreamEvent::NodeStart {
            header: NodeHeader::Image { .. } | NodeHeader::File { .. } | NodeHeader::Audio { .. },
            ..
        }
        | UrpStreamEvent::NodeDelta {
            delta:
                NodeDelta::Image { .. }
                | NodeDelta::File { .. }
                | NodeDelta::Audio {
                    source: AudioSource::Url { .. },
                    ..
                },
            ..
        } => Err("Chat Completions responses cannot represent ordinary media content".into()),
        UrpStreamEvent::NodeDone { node, .. } => {
            validate_response_nodes(std::slice::from_ref(node))
        }
        UrpStreamEvent::ResponseDone { output, .. } => output
            .iter()
            .try_for_each(|entry| validate_response_nodes(std::slice::from_ref(&entry.node))),
        _ => Ok(()),
    }
}
