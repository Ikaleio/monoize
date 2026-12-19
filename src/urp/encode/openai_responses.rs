//! OpenAI Responses encoder: URP requests and responses to Responses wire objects.

mod image_generation;
mod input_items;
pub(crate) use input_items::{encode_history_items, sanitize_request_input_item};
mod items;
mod media;
mod reasoning;
mod request;
mod response;
mod tool_items;
mod tools;
mod usage;

pub(crate) use image_generation::encode_image_generation_call_item;
pub(crate) use items::{encode_provider_item_for_responses, generated_audio_part};
pub(crate) use reasoning::merge_reasoning_extra;
pub(crate) use request::{clone_for_request_echo, response_request_echo};
pub use request::{
    encode_request, encode_request_checked, encode_request_with_context,
    encode_request_with_context_consuming,
};
pub use response::{encode_response, encode_response_checked};
pub(crate) use response::{
    encode_response_validated, prepare_response_nodes, synthesized_response_controls,
};
pub(crate) use tool_items::encode_tool_result_output;
pub(crate) use usage::encode_usage;
