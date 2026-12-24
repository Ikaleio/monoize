//! The rules that come with the gateway.

mod cache;
mod field;
mod image_tool;
mod prompt;
mod reasoning;

use super::Definition;

pub static ALL: [&Definition; 15] = [
    &field::SET,
    &field::REMOVE,
    &field::MAX_TOKENS,
    &prompt::INJECT_SYSTEM,
    &prompt::STRIP_BILLING_HEADER,
    &reasoning::STRIP_INPUT,
    &reasoning::STRIP_OUTPUT,
    &reasoning::SUMMARY_HEADING,
    &cache::MESSAGES_AUTO,
    &cache::MESSAGES_SYSTEM,
    &cache::MESSAGES_TOOL_USE,
    &cache::USER_ID,
    &cache::OPENAI_KEY,
    &cache::OPENAI_TOOL_USE,
    &image_tool::ENABLE,
];
