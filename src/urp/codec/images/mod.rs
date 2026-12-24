//! The protocols that only make images.
//!
//! An image model takes one prompt, pictures and options, and any client can ask for one. [`ask`]
//! therefore reduces every request to these parts before a codec writes them. Only [`openai`] also
//! has clients.

mod answer;
mod ask;
mod form;
pub mod openai;
pub mod openrouter;
mod options;
mod picture;
pub mod replicate;
mod stream;
mod usage;

pub(crate) use ask::count_pictures;
pub(crate) use form::decoded_len;
pub use form::{FormField, FormValue, form_from_fields};

use serde_json::Value;

/// OpenAI has an endpoint for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Generation,
    Edit,
}

/// The body of an upstream request.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    Json {
        operation: Operation,
        value: Value,
    },
    /// Multipart parts in their order on the wire. Only an edit has them.
    Form(Vec<FormField>),
}

impl Body {
    pub fn operation(&self) -> Operation {
        match self {
            Self::Json { operation, .. } => *operation,
            Self::Form(_) => Operation::Edit,
        }
    }
}
