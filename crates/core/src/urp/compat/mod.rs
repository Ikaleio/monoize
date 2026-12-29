//! What a channel, a model or a client needs beyond the rules of its protocol.

mod builtins;
pub mod client;
mod compaction;
mod conversation;
pub mod frame_limit;
mod images;
mod markdown;
pub mod output;
pub mod request;
mod think;
pub mod tools;
pub mod wire;

pub use builtins::{ProtocolToolRuleSet, ProtocolToolRules, supports_web_search};
pub(crate) use builtins::{admit_search, is_search};
