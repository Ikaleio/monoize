use super::*;

pub fn responses_ws_create_payload(mut body: serde_json::Value) -> serde_json::Value {
    if let Some(object) = body.as_object_mut() {
        object.remove("stream");
        object.remove("background");
        object.remove("generate");
        if object.get("previous_response_id") != Some(&Value::Null) {
            object.remove("previous_response_id");
        }
        object.remove("type");
        object.insert("type".into(), serde_json::json!("response.create"));
    }
    body
}

pub fn responses_authorization_header(api_key: &str) -> (String, String) {
    ("Authorization".to_string(), format!("Bearer {api_key}"))
}

pub fn responses_ws_beta_header() -> (String, String) {
    ("OpenAI-Beta".to_string(), RESPONSES_WS_BETA.to_string())
}

/// Zero-DOM top-level event summary decoded directly via `serde_json` borrowed
/// deserialization (no `Value` tree allocation). Returns `None` on escaped keys,
/// duplicate `type`/`stream_id`, or syntax errors so callers fall back to `Value`.
pub(crate) struct TopLevelEvent<'a> {
    pub(crate) kind: &'a str,
    pub(crate) has_stream_id: bool,
    pub(crate) sequence_number: Option<i64>,
    pub(crate) has_response_field: bool,
    pub(crate) has_response_id: bool,
    pub(crate) has_encrypted_content: bool,
}

pub(crate) fn hot_midstream_event_static(kind: &str) -> Option<&'static str> {
    match kind {
        "response.output_text.delta" => Some("response.output_text.delta"),
        "response.output_text.done" => Some("response.output_text.done"),
        "response.reasoning_summary_text.delta" => Some("response.reasoning_summary_text.delta"),
        "response.reasoning_summary_text.done" => Some("response.reasoning_summary_text.done"),
        "response.reasoning_text.delta" => Some("response.reasoning_text.delta"),
        "response.reasoning_text.done" => Some("response.reasoning_text.done"),
        "response.function_call_arguments.delta" => Some("response.function_call_arguments.delta"),
        "response.function_call_arguments.done" => Some("response.function_call_arguments.done"),
        "response.content_part.added" => Some("response.content_part.added"),
        "response.content_part.done" => Some("response.content_part.done"),
        "response.output_item.added" => Some("response.output_item.added"),
        "response.in_progress" => Some("response.in_progress"),
        "response.refusal.delta" => Some("response.refusal.delta"),
        "response.refusal.done" => Some("response.refusal.done"),
        "response.audio.delta" => Some("response.audio.delta"),
        "response.audio.done" => Some("response.audio.done"),
        "response.audio.transcript.delta" => Some("response.audio.transcript.delta"),
        "response.audio.transcript.done" => Some("response.audio.transcript.done"),
        "response.custom_tool_call_input.delta" => Some("response.custom_tool_call_input.delta"),
        "response.custom_tool_call_input.done" => Some("response.custom_tool_call_input.done"),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ControlRejectionKind {
    UnsupportedInterrupt,
    UnsupportedSteer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UpstreamEventLifecycle {
    Created,
    Midstream,
    ControlRejection(ControlRejectionKind),
    Terminal,
}

pub(super) fn classify_control_rejection(
    kind: &str,
    value: &Value,
) -> Option<ControlRejectionKind> {
    if kind != "error" || value.get("response").is_some() {
        return None;
    }
    let code = value.pointer("/error/code").and_then(Value::as_str);
    if code == Some("invalid_interrupt")
        || value
            .pointer("/error/message")
            .and_then(Value::as_str)
            .or_else(|| value.get("message").and_then(Value::as_str))
            .map(str::trim)
            == Some(r#"unsupported websocket event "response.interrupt""#)
    {
        return Some(ControlRejectionKind::UnsupportedInterrupt);
    }
    if matches!(
        code,
        Some("invalid_request_type" | "unsupported_request_type" | "unsupported_event_type")
    ) {
        return Some(ControlRejectionKind::UnsupportedSteer);
    }
    None
}

pub(super) fn is_terminal_response_event(kind: &str) -> bool {
    matches!(
        kind,
        "response.completed"
            | "response.done"
            | "response.failed"
            | "response.incomplete"
            | "response.cancelled"
    )
}

pub(super) fn classify_upstream_event(value: &Value) -> UpstreamEventLifecycle {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    if kind == "response.created" {
        return UpstreamEventLifecycle::Created;
    }
    if is_terminal_response_event(kind) {
        return UpstreamEventLifecycle::Terminal;
    }
    if kind == "error" {
        return match classify_control_rejection(kind, value) {
            Some(rejection) => UpstreamEventLifecycle::ControlRejection(rejection),
            None => UpstreamEventLifecycle::Terminal,
        };
    }
    UpstreamEventLifecycle::Midstream
}

pub(crate) fn is_hot_midstream_event(kind: &str) -> bool {
    hot_midstream_event_static(kind).is_some()
}

struct NestedScanSeed<'a> {
    has_response_id: &'a mut bool,
    has_encrypted_content: &'a mut bool,
}

impl<'de> serde::de::DeserializeSeed<'de> for NestedScanSeed<'_> {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for NestedScanSeed<'_> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq
            .next_element_seed(NestedScanSeed {
                has_response_id: self.has_response_id,
                has_encrypted_content: self.has_encrypted_content,
            })?
            .is_some()
        {}
        Ok(())
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(key) = map.next_key::<&'de str>()? {
            if key == "response_id" {
                *self.has_response_id = true;
            } else if key == "encrypted_content" {
                *self.has_encrypted_content = true;
            }
            map.next_value_seed(NestedScanSeed {
                has_response_id: self.has_response_id,
                has_encrypted_content: self.has_encrypted_content,
            })?;
        }
        Ok(())
    }
}

impl<'de> serde::Deserialize<'de> for TopLevelEvent<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TopLevelVisitor;

        impl<'de> serde::de::Visitor<'de> for TopLevelVisitor {
            type Value = TopLevelEvent<'de>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON event object")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                use serde::de::Error;
                let mut kind: Option<&'de str> = None;
                let mut has_stream_id = false;
                let mut sequence_number: Option<i64> = None;
                let mut has_response_field = false;
                let mut has_response_id = false;
                let mut has_encrypted_content = false;

                while let Some(key) = map.next_key::<&'de str>()? {
                    match key {
                        "type" => {
                            if kind.is_some() {
                                return Err(Error::duplicate_field("type"));
                            }
                            kind = Some(map.next_value::<&'de str>()?);
                        }
                        "stream_id" => {
                            if has_stream_id {
                                return Err(Error::duplicate_field("stream_id"));
                            }
                            has_stream_id = true;
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                        "sequence_number" => {
                            if sequence_number.is_some() {
                                return Err(Error::duplicate_field("sequence_number"));
                            }
                            sequence_number = Some(map.next_value::<i64>()?);
                        }
                        other => {
                            match other {
                                "response" => has_response_field = true,
                                "response_id" => has_response_id = true,
                                "encrypted_content" => has_encrypted_content = true,
                                _ => {}
                            }
                            map.next_value_seed(NestedScanSeed {
                                has_response_id: &mut has_response_id,
                                has_encrypted_content: &mut has_encrypted_content,
                            })?;
                        }
                    }
                }
                let kind = kind.ok_or_else(|| Error::missing_field("type"))?;
                Ok(TopLevelEvent {
                    kind,
                    has_stream_id,
                    sequence_number,
                    has_response_field,
                    has_response_id,
                    has_encrypted_content,
                })
            }
        }

        deserializer.deserialize_map(TopLevelVisitor)
    }
}

pub(crate) fn inspect_top_level_event(text: &str) -> Option<TopLevelEvent<'_>> {
    serde_json::from_str(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn responses_ws_create_payload_strips_transport_fields() {
        let body = serde_json::json!({
            "model": "gpt-5",
            "stream": true,
            "background": false,
            "generate": true,
            "previous_response_id": "resp_old",
            "type": "response.create",
            "input": []
        });
        let payload = responses_ws_create_payload(body);
        let object = payload.as_object().unwrap();
        assert_eq!(
            object.get("type").and_then(serde_json::Value::as_str),
            Some("response.create")
        );
        assert!(!object.contains_key("stream"));
        assert!(!object.contains_key("background"));
        assert!(!object.contains_key("generate"));
        assert!(!object.contains_key("previous_response_id"));
        assert_eq!(
            object.get("model").and_then(serde_json::Value::as_str),
            Some("gpt-5")
        );
    }

    #[test]
    fn inspect_top_level_event_handles_escapes_floats_and_nested_keys() {
        let raw = r#"{"type":"response.output_text.delta","sequence_number":7,"delta":"quote \"here\" \n","score":0.95}"#;
        let ev = inspect_top_level_event(raw).expect("valid event");
        assert_eq!(ev.kind, "response.output_text.delta");
        assert_eq!(ev.sequence_number, Some(7));
        assert!(!ev.has_stream_id);
        assert!(!ev.has_response_field);
        assert!(!ev.has_response_id);
        assert!(!ev.has_encrypted_content);

        let nested = r#"{"type":"response.output_item.added","item":{"type":"reasoning","encrypted_content":"enc","meta":{"response_id":"r1"}}}"#;
        let ev = inspect_top_level_event(nested).expect("nested event");
        assert!(ev.has_response_id);
        assert!(ev.has_encrypted_content);

        let with_sid = r#"{"type":"response.output_text.delta","stream_id":"lane-1"}"#;
        assert!(
            inspect_top_level_event(with_sid)
                .expect("sid")
                .has_stream_id
        );

        // Duplicate type/stream_id or malformed JSON returns None to trigger Value fallback.
        assert!(inspect_top_level_event(r#"{"type":"a","type":"b"}"#).is_none());
        assert!(
            inspect_top_level_event(r#"{"type":"a","stream_id":"1","stream_id":"2"}"#).is_none()
        );
        assert!(inspect_top_level_event(r#"{"type":"a""#).is_none());
    }

    #[test]
    fn classify_upstream_event_aligns_terminal_and_control_rejections() {
        for kind in [
            "response.completed",
            "response.done",
            "response.failed",
            "response.incomplete",
            "response.cancelled",
        ] {
            assert_eq!(
                classify_upstream_event(&json!({"type": kind})),
                UpstreamEventLifecycle::Terminal
            );
        }
        assert_eq!(
            classify_upstream_event(&json!({"type": "response.created"})),
            UpstreamEventLifecycle::Created
        );
        assert_eq!(
            classify_upstream_event(&json!({
                "type": "error",
                "error": {"code": "invalid_interrupt"}
            })),
            UpstreamEventLifecycle::ControlRejection(ControlRejectionKind::UnsupportedInterrupt)
        );
        assert_eq!(
            classify_upstream_event(&json!({
                "type": "error",
                "message": " unsupported websocket event \"response.interrupt\" "
            })),
            UpstreamEventLifecycle::ControlRejection(ControlRejectionKind::UnsupportedInterrupt)
        );
        assert_eq!(
            classify_upstream_event(&json!({
                "type": "error",
                "error": {"code": "unsupported_event_type"}
            })),
            UpstreamEventLifecycle::ControlRejection(ControlRejectionKind::UnsupportedSteer)
        );
        // An error carrying a response object is terminal, not a mid-stream control rejection.
        assert_eq!(
            classify_upstream_event(&json!({
                "type": "error",
                "response": {"id": "resp_1"},
                "error": {"code": "unsupported_event_type"}
            })),
            UpstreamEventLifecycle::Terminal
        );
        assert_eq!(
            classify_upstream_event(&json!({
                "type": "error",
                "error": {"code": "server_error"}
            })),
            UpstreamEventLifecycle::Terminal
        );
    }
}
