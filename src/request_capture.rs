//! Records what really went over the wire, for the API keys that ask for it.
//!
//! The request path hands pieces to a queue and never waits ([`record`]). One thread appends them to
//! a file per request, another one compresses finished files ([`writer`]) and moves out the long
//! texts that other captures have as well ([`shared`]). The database only knows whose capture it is
//! and how long it lives ([`store`]).

use monoize_core::capture::AttemptInfo;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod headers;
mod queue;
mod record;
mod shared;
mod store;
mod view;
mod writer;

pub use store::{CaptureReady, CaptureRecord, RequestCaptureStore};
pub use view::ReadError;

const FORMAT_VERSION: u32 = 3;
/// The first line of a file. It has everything that the database needs, so that a file which a
/// crash left behind can still be registered.
#[derive(Serialize, Deserialize)]
struct Opening {
    /// Tells running captures apart. Means nothing after a restart.
    #[serde(skip)]
    capture: u64,
    #[serde(skip)]
    max_bytes: usize,
    id: String,
    request_id: String,
    user_id: String,
    api_key_id: String,
    created_at: String,
    created_at_ms: i64,
    /// How long an abnormal capture lives.
    retention_ms: i64,
    protocol: String,
    stream: bool,
}

impl Opening {
    fn first_line(&self) -> Value {
        let mut line = json!({"k": "start", "v": FORMAT_VERSION});
        let Ok(Value::Object(fields)) = serde_json::to_value(self) else {
            unreachable!("a struct with named fields is an object");
        };
        line.as_object_mut()
            .expect("written as an object above")
            .extend(fields);
        line
    }
}

/// A file that gets no more pieces.
struct Finished {
    opening: Opening,
    is_abnormal: bool,
}

fn attempt_line(info: &AttemptInfo, at_ms: u64) -> Value {
    json!({
        "k": "attempt",
        "t": at_ms,
        "n": info.number,
        "provider_id": info.provider_id,
        "channel_id": info.channel_id,
        "provider_type": info.provider_type.as_str(),
        "upstream_model": info.upstream_model,
        "transforms": info.transforms,
    })
}
