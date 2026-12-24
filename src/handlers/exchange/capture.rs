//! What a capture session records of one attempt.

use super::*;
use crate::request_capture::{AttemptDumpInput, SseFrameCapture, build_attempt_dump};

#[derive(Default)]
pub(super) struct Dump {
    pub(super) attempt_number: u32,
    pub(super) model: String,
    pub(super) path: String,
    /// After the rules.
    pub(super) request: Option<Request>,
    pub(super) rules: Value,
    /// What went over the wire. Nothing is recorded of an attempt that sent nothing.
    pub(super) sent: Option<Value>,
    /// The native body of an answer in one piece.
    pub(super) received: Option<Value>,
}

/// How the attempt ended.
#[derive(Default)]
pub(super) struct DumpAnswer<'a> {
    pub(super) frames: Option<&'a SseFrameCapture>,
    /// The answer of an upstream that streamed, put together.
    pub(super) response: Option<&'a Response>,
    pub(super) error: Option<Value>,
}

impl DumpAnswer<'_> {
    pub(super) fn error(error: &AppError) -> Self {
        let message = error.internal_message.as_ref().unwrap_or(&error.message);
        Self {
            error: Some(json!({
                "message": message,
                "code": error.upstream_code.as_ref().unwrap_or(&error.code),
                "status": error.upstream_status.unwrap_or(error.status.as_u16()),
            })),
            ..Self::default()
        }
    }
}

impl Dump {
    pub(super) async fn push(self, call: &Call, attempt: &MonoizeAttempt, answer: DumpAnswer<'_>) {
        let (Some(session), Some(sent)) = (&call.capture.session, self.sent) else {
            return;
        };
        let frames = match answer.frames {
            Some(frames) => Some(frames.snapshot().await),
            None => None,
        };
        let dump = build_attempt_dump(AttemptDumpInput {
            attempt_number: self.attempt_number,
            provider_id: &attempt.provider_id,
            channel_id: Some(&attempt.channel_id),
            provider_type: attempt.provider_type,
            logical_model: &call.logical_model,
            upstream_model: &self.model,
            upstream_path: &self.path,
            raw_input: call.capture.raw_input.as_ref().clone(),
            transformed_urp_request: self.request.as_ref(),
            upstream_request: sent,
            downstream_response: self.received,
            reconstructed_urp_response: answer.response,
            downstream_sse_frames: frames,
            transform_chain: self.rules,
            error: answer.error,
        });
        session.push_attempt(dump).await;
    }
}
