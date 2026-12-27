//! URP: the one representation between every wire protocol.
//!
//! - A conversation is a flat list of [`Node`]s. A node names the message it came from, and an
//!   encoder for another protocol may ignore that name and group nodes by its own rules.
//! - A typed field is the only owner of its value. What a protocol wrote around the typed values
//!   lives in a [`Native`] layout, which only the codec of that protocol can read.
//! - A member earns a typed field when code outside the codecs acts on it, or when two protocols
//!   can express it. Every other member stays in the layout.
//! - No type uses `serde(flatten)`, so an unknown member can never turn into a typed field.

#[macro_use]
mod open_enum;
pub mod capabilities;
#[cfg(debug_assertions)]
pub mod check;
pub mod codec;
pub mod compat;
mod content;
mod dialect;
mod forward;
pub mod image_generation;
mod layout;
mod loss;
mod node;
pub mod reasoning;
pub mod remote;
mod request;
mod response;
mod shared;
mod stream;
pub(crate) mod tool_call_json;
pub(crate) mod units;

pub use content::*;
pub use dialect::ChatDialect;
pub use forward::{ForwardPolicy, Target};
pub use image_generation::ImageGenerationOptions;
pub use layout::*;
pub use loss::*;
pub use node::*;
pub use open_enum::Unknown;
pub use request::*;
pub use response::*;
pub use shared::Shared;
pub use stream::*;

use serde::{Deserialize, Serialize};

/// A wire protocol with its own native objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Responses,
    ChatCompletion,
    Messages,
    Gemini,
    OpenaiImage,
    OpenrouterImage,
    Replicate,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::ChatCompletion => "chat_completion",
            Self::Messages => "messages",
            Self::Gemini => "gemini",
            Self::OpenaiImage => "openai_image",
            Self::OpenrouterImage => "openrouter_image",
            Self::Replicate => "replicate",
        }
    }

    /// The kinds of output that an answer can hold. A model may still be able to do less.
    pub fn output_modalities(self) -> &'static [Modality] {
        match self {
            // The image generation tool draws.
            Self::Responses => &[Modality::Text, Modality::Image],
            // Aggregators added images to Chat.
            Self::ChatCompletion | Self::Gemini => {
                &[Modality::Text, Modality::Image, Modality::Audio]
            }
            Self::Messages => &[Modality::Text],
            Self::OpenaiImage | Self::OpenrouterImage => &[Modality::Image],
            // It runs models of every kind.
            Self::Replicate => &[
                Modality::Text,
                Modality::Image,
                Modality::Audio,
                Modality::Video,
            ],
        }
    }
}

fn is_false(value: &bool) -> bool {
    !value
}
