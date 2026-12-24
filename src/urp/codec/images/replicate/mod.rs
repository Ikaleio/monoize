//! Predictions of Replicate. The gateway only calls it, so there are no clients. Its models make
//! images, and some of them write text.

mod request;
mod response;

pub use request::encode_request;
pub use response::{StreamDecoder, decode_error, decode_response};

use crate::urp::Protocol;

const ORIGIN: Protocol = Protocol::Replicate;
