use super::*;

/// WS12b shape of a steer that the routed upstream cannot apply.
fn steering_not_supported(public_response_id: &str, input: Value) -> Value {
    json!({
        "type": "response.steer.failed",
        "steer": {
            "id": format!("steer_{}", uuid::Uuid::new_v4().simple()),
            "previous_response_id": public_response_id,
            "input": input,
        },
        "error": {
            "type": "invalid_request_error",
            "code": "steering_not_supported",
            "message": "The routed upstream does not support steering; resend the input with response.create.",
        },
    })
}

#[derive(PartialEq, Eq)]
pub(super) enum InterruptDelivery {
    Unsent,
    AwaitingAcknowledgement,
    Settled,
    Unsupported,
}

#[derive(Default)]
pub(super) struct FeederSteering {
    pub(super) receiver: Option<mpsc::Receiver<Value>>,
    pub(super) pending_steer_parts: usize,
    pub(super) pending_steers: VecDeque<Value>,
    pub(super) sent_steers: VecDeque<Value>,
    pub(super) accepted_steers: Vec<(String, Value)>,
    pub(super) successor: bool,
}

impl TurnFeeder {
    pub(super) async fn interrupt_acknowledgement(&mut self, kind: &str, mut value: Value) {
        if let Some(id) = value.get("response_id").and_then(Value::as_str)
            && self.upstream_id.as_deref() == Some(id)
        {
            if self.interrupt_delivery == InterruptDelivery::AwaitingAcknowledgement {
                self.interrupt_delivery = InterruptDelivery::Settled;
            }
            if kind == "response.interrupt.failed" {
                self.show_decoder(&value).await;
            }
        }
        if !self.turn.is_disconnected() {
            if let Some(public) = value
                .get("response_id")
                .and_then(Value::as_str)
                .and_then(|id| self.public_id_for(id))
            {
                value["response_id"] = Value::String(public);
            }
            self.relay(value);
        }
    }

    pub(super) async fn reject_unsupported_interrupt(&mut self, kind: &str, value: &Value) -> bool {
        if self.terminal
            || self.interrupt_delivery != InterruptDelivery::AwaitingAcknowledgement
            || find_response_id(value).is_some_and(|id| self.upstream_id.as_deref() != Some(id))
            || !self.is_interrupt_refusal(kind, value)
        {
            return false;
        }
        self.interrupt_delivery = InterruptDelivery::Unsupported;
        // The upstream does not know the event, so it reports a plain error.
        self.show_decoder(&json!({
            "type": "response.interrupt.failed",
            "response_id": self.upstream_id,
        }))
        .await;
        if !self.turn.is_disconnected()
            && *self.turn.control.borrow() == ResponsesWsControl::Interrupt
        {
            self.turn.state.interrupt_fallback.notify_one();
        }
        true
    }

    /// Upstreams word it in many ways. The response already runs, so a complaint about an invalid
    /// request can only mean what was sent after its create.
    fn is_interrupt_refusal(&self, kind: &str, value: &Value) -> bool {
        match event::classify_control_rejection(kind, value) {
            Some(event::ControlRejectionKind::UnsupportedInterrupt) => true,
            Some(event::ControlRejectionKind::UnsupportedSteer) => {
                self.steering.sent_steers.is_empty()
            }
            None => {
                kind == "error"
                    && value.get("response").is_none()
                    && value.pointer("/error/type").and_then(Value::as_str)
                        == Some("invalid_request_error")
            }
        }
    }

    pub(super) fn steer_acknowledgement(&mut self, kind: &str, mut value: Value) -> FeedFlow {
        if let Some(id) = value
            .pointer("/steer/previous_response_id")
            .and_then(Value::as_str)
            && self.upstream_id.as_deref() != Some(id)
        {
            if let Some(public) = self.public_id_for(id) {
                value["steer"]["previous_response_id"] = Value::String(public);
                self.relay(value);
            }
            return FeedFlow::Continue;
        }
        let steer_id = value
            .pointer("/steer/id")
            .and_then(Value::as_str)
            .map(str::to_string);
        if kind == "response.steer.accepted" {
            let input = self.steering.sent_steers.pop_front().unwrap_or(Value::Null);
            if let Some(steer_id) = steer_id {
                self.steering.accepted_steers.push((steer_id, input));
            }
        } else {
            let was_accepted = steer_id.as_ref().is_some_and(|steer_id| {
                self.steering
                    .accepted_steers
                    .iter()
                    .any(|(id, _)| id == steer_id)
            });
            if was_accepted {
                if kind == "response.steer.pending"
                    && let Some(position) = self
                        .steering
                        .accepted_steers
                        .iter()
                        .position(|(id, _)| Some(id) == steer_id.as_ref())
                {
                    // The upstream prepends this input to the next create;
                    // full replays must contain it too (WS7, WS2h item 2).
                    let (_, input) = self.steering.accepted_steers.remove(position);
                    self.steering.pending_steer_parts += steer_content_parts(&input);
                    if let Ok(mut pending) = self.turn.state.pending_steers.lock() {
                        pending.push(input);
                    }
                }
                self.steering
                    .accepted_steers
                    .retain(|(id, _)| Some(id) != steer_id.as_ref());
            } else {
                // A rejection without prior acceptance answers the oldest
                // unacknowledged sent steer.
                self.steering.sent_steers.pop_front();
            }
        }
        if let Some(public) = value
            .pointer("/steer/previous_response_id")
            .and_then(Value::as_str)
            .and_then(|id| self.public_id_for(id))
        {
            value["steer"]["previous_response_id"] = Value::String(public);
        }
        self.relay(value);
        if self.terminal && self.steers_resolved() {
            FeedFlow::Finish
        } else {
            FeedFlow::Continue
        }
    }

    pub(super) fn reject_unsupported_steer(&mut self, kind: &str, value: &Value) -> bool {
        if !self.steering.sent_steers.is_empty()
            && event::classify_control_rejection(kind, value)
                == Some(event::ControlRejectionKind::UnsupportedSteer)
        {
            // WS2i: an upstream without steering rejects the event type while its
            // response keeps streaming; this error belongs to the steer.
            let input = self.steering.sent_steers.pop_front().unwrap_or(Value::Null);
            self.turn
                .state
                .steer_rejected
                .store(true, Ordering::Release);
            if let Some(route) = self.source.slot.route
                && let Ok(mut channels) = STEERING_REJECTING_CHANNELS.lock()
                && channels.len() < 1024
            {
                channels.insert(route);
            }
            self.relay(steering_not_supported(&self.turn.public_id(), input));
            return true;
        }
        false
    }

    pub(super) fn steers_resolved(&self) -> bool {
        self.steering.accepted_steers.is_empty() && self.steering.sent_steers.is_empty()
    }

    pub(super) async fn send_interrupt_if_ready(&mut self) {
        if !self.interrupt_requested
            || self.interrupt_delivery != InterruptDelivery::Unsent
            || self.terminal
        {
            return;
        }
        let (Some(upstream_id), Some(session)) =
            (self.upstream_id.clone(), self.source.session.as_mut())
        else {
            return;
        };
        self.interrupt_delivery = InterruptDelivery::Settled;
        let frame = json!({
            "type": "response.interrupt",
            "response_id": upstream_id,
            "mode": "discard_partial_items",
        });
        match timeout(self.idle, session.send_text(frame.to_string())).await {
            Ok(Ok(())) => {
                self.interrupt_delivery = InterruptDelivery::AwaitingAcknowledgement;
                self.show_decoder(&frame).await;
            }
            Ok(Err(error)) => {
                self.control_uncertain = true;
                tracing::warn!(%error, "upstream WebSocket interrupt send failed; draining usage")
            }
            Err(_) => {
                self.control_uncertain = true;
                tracing::warn!("upstream WebSocket interrupt send timed out; draining usage");
            }
        }
    }

    /// WS2g: shows the decoder an interrupt, or its failure. In between, an
    /// item that the terminal `output` lacks was discarded. The decoder sees
    /// the request and not its acknowledgement, because some upstreams never
    /// acknowledge.
    async fn show_decoder(&mut self, event: &Value) {
        if self.decoder_gone {
            return;
        }
        let kind = event["type"].as_str().unwrap_or_default().to_owned();
        let _ = self.frames.send(Ok((kind, event.to_string()))).await;
    }

    pub(super) async fn send_steers_if_ready(&mut self) {
        if self.interrupt_requested || self.terminal {
            return;
        }
        let (Some(upstream_id), Some(session)) =
            (self.upstream_id.clone(), self.source.session.as_mut())
        else {
            return;
        };
        while let Some(input) = self.steering.pending_steers.pop_front() {
            let frame = json!({
                "type": "response.steer",
                "previous_response_id": upstream_id,
                "input": input,
            });
            match timeout(self.idle, session.send_text(frame.to_string())).await {
                Ok(Ok(())) => self.steering.sent_steers.push_back(input),
                _ => {
                    self.control_uncertain = true;
                    self.turn
                        .state
                        .steer_rejected
                        .store(true, Ordering::Release);
                    self.turn.lane.relay_event(
                        json!({
                            "type": "response.steer.failed",
                            "steer": {
                                "id": format!("steer_{}", uuid::Uuid::new_v4().simple()),
                                "previous_response_id": self.turn.public_id(),
                                "input": input,
                            },
                            "error": {
                                "type": "invalid_request_error",
                                "code": "response_not_active",
                                "message": "This response no longer accepts steering input.",
                            },
                        }),
                        false,
                    );
                }
            }
        }
    }
}
