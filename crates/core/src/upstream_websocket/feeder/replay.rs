use super::control::InterruptDelivery;
use super::*;

/// Stored responses one lane may continue besides its latest.
const MAX_STORED_PARENTS: usize = 16;

enum WarmReplayOutcome {
    Sent,
    Fallback(Value),
    Aborted,
}

impl TurnFeeder {
    pub(super) async fn drop_session(&mut self) {
        self.source.slot.lease = None;
        if let Some(mut session) = self.source.session.take() {
            session.close().await;
        }
    }

    pub(super) async fn abort_replay(&mut self, message: impl Into<String>) -> bool {
        self.drop_session().await;
        self.source.slot.forget_session_state();
        self.fail(
            StatusCode::BAD_GATEWAY,
            "upstream_websocket_delivery_unknown",
            message.into(),
        )
        .await;
        false
    }

    async fn abort_pre_write_replay(
        &mut self,
        code: &'static str,
        message: impl Into<String>,
    ) -> bool {
        self.abort_pre_write_replay_with(code, message.into(), Vec::new())
            .await
    }

    async fn abort_pre_write_replay_with(
        &mut self,
        code: &'static str,
        message: String,
        headers: crate::error::ForwardedHeaders,
    ) -> bool {
        self.drop_session().await;
        self.source.slot.forget_session_state();
        // The prior create was explicitly rejected and zero bytes of the replay
        // were written, so another Channel may still safely run this turn.
        self.turn
            .state
            .create_rejected
            .store(true, Ordering::Release);
        let mut error = AppError::new(StatusCode::BAD_GATEWAY, code.to_string(), message)
            .with_type("server_error");
        error.forwarded_headers = headers;
        let _ = self.frames.send(Err(error)).await;
        false
    }

    fn replay_cancelled(&self) -> bool {
        self.turn.is_disconnected()
            || *self.turn.control.borrow() != ResponsesWsControl::Running
            || self.source.slot.generation != self.source.target.pool.generation()
    }

    /// The tag a full resend keeps on the same live socket: the lane's mux slot,
    /// its verbatim name (possibly none) on the connection's dedicated socket,
    /// or none on a socket of its own. A rejected parent leaves the socket open.
    fn warm_replay_tag(&self, mux_rejected: bool) -> Option<Option<String>> {
        if mux_rejected {
            return None;
        }
        if let Some(binding) = &self.source.slot.preserve {
            return binding.is_live().then(|| binding.key.clone());
        }
        if !self.source.multiplexed {
            return self.source.session.is_some().then_some(None);
        }
        self.source.slot.lease.as_ref().and_then(|lease| {
            let hub = lease.hub.as_ref()?;
            (!hub.send_closed() && !hub.is_retiring())
                .then(|| lease.stream.as_ref().map(|s| Some(s.id().to_string())))
                .flatten()
        })
    }

    async fn try_warm_replay(
        &mut self,
        payload: Value,
        compact_size: usize,
        stream_id: Option<String>,
    ) -> WarmReplayOutcome {
        let (payload, warm_text) = match encode_create(
            payload,
            None,
            stream_id,
            self.source.spool_bytes,
            compact_size,
        )
        .await
        {
            Ok(encoded) => encoded,
            Err(error) => {
                self.abort_replay(error).await;
                return WarmReplayOutcome::Aborted;
            }
        };
        let bytes = warm_text.len();
        if self.replay_cancelled() {
            self.abort_replay("WebSocket replay unavailable").await;
            return WarmReplayOutcome::Aborted;
        }
        if bytes > message_max_bytes() {
            return WarmReplayOutcome::Fallback(payload);
        }
        let Some(session) = self.source.session.as_mut() else {
            return WarmReplayOutcome::Fallback(payload);
        };
        // Clear stale continuation metadata while keeping the warm Hub lease + slot.
        self.source.slot.clear_continuation_state();
        if let Some(lease) = self.source.slot.lease.as_mut() {
            lease.anchor = None;
            lease.reusable = false;
            lease.turn_state = None;
        }
        let write_timeout = super::super::write_timeout(self.source.target.timeout_ms, bytes);
        let captured = self.turn.state.capture_enabled().then(|| warm_text.clone());
        let sent = session.send_create(warm_text, write_timeout).await;
        if let Some(frame) = captured
            && !matches!(sent, Err(SendCreateError::BeforeWrite(_)))
        {
            self.turn.state.capture_frame(frame);
        }
        match sent {
            Ok(()) => {
                drop(payload);
                metrics::counter!("monoize_responses_ws_bytes_total", "input" => "replay")
                    .increment(bytes as u64);
                self.source.sent_at = tokio::time::Instant::now();
                self.source.incremental = false;
                self.buffered.clear();
                self.decided = false;
                self.upstream_id = None;
                WarmReplayOutcome::Sent
            }
            // Hub closed or rejected before writing any bytes: fall through
            // cleanly to cold connection fallback.
            Err(SendCreateError::BeforeWrite(_)) => WarmReplayOutcome::Fallback(payload),
            Err(SendCreateError::Uncertain(error)) => {
                drop(payload);
                self.abort_replay(error).await;
                WarmReplayOutcome::Aborted
            }
        }
    }

    async fn cold_replay(&mut self, payload: Value, compact_size: usize) -> bool {
        let (_, text) =
            match encode_create(payload, None, None, self.source.spool_bytes, compact_size).await {
                Ok(encoded) => encoded,
                Err(error) => {
                    return self
                        .abort_pre_write_replay("upstream_websocket_encode_failed", error)
                        .await;
                }
            };
        let bytes = text.len();
        let write_timeout = super::super::write_timeout(self.source.target.timeout_ms, bytes);
        if self.replay_cancelled() {
            return self.abort_replay("WebSocket replay unavailable").await;
        }
        if bytes > message_max_bytes() {
            return self
                .abort_pre_write_replay(
                    "upstream_websocket_encode_failed",
                    "WebSocket replay exceeds message size limit",
                )
                .await;
        }
        self.drop_session().await;
        self.source.slot.forget_session_state();
        let mut session = match connect_with_turn_state(&self.source.target, None).await {
            Ok(session) => session,
            Err(error) => {
                let headers = error.forwarded_headers();
                return self
                    .abort_pre_write_replay_with(
                        "upstream_websocket_handshake_failed",
                        error.into_message(),
                        headers,
                    )
                    .await;
            }
        };
        if let Some(turn_state) = session.handshake_turn_state() {
            self.source.slot.turn_state = Some(turn_state);
        }
        if self.source.target.options.pooled()
            && let Some(route) = self.source.slot.route
            && let Some(permit) = self.source.target.pool.reserve(&self.source.target)
        {
            let scope = pool::Scope {
                route,
                parent_route: self.source.target.parent_route(route),
                static_route: self.source.target.static_route(),
                has_dynamic_affinity: self.source.target.has_dynamic_affinity(),
                generation: self.source.slot.generation,
                identity: self.source.slot.identity,
                hint: self.source.slot.hint,
                policy: self.source.target.policy,
            };
            let checkout = self.source.target.pool.attach(
                scope,
                pool::AttachMode::Single,
                session,
                permit,
                tokio::time::Instant::now(),
                "replay",
            );
            self.source.slot.lease = Some(checkout.lease);
            session = checkout.socket;
        }
        if self.replay_cancelled() {
            session.close().await;
            return self.abort_replay("WebSocket replay unavailable").await;
        }
        if self.turn.state.capture_enabled() {
            self.turn.state.capture_frame(text.clone());
        }
        if let Err(error) = timeout(write_timeout, session.send_text(text))
            .await
            .unwrap_or_else(|_| Err("upstream WebSocket replay write timed out".into()))
        {
            session.close().await;
            return self.abort_replay(error).await;
        }
        metrics::counter!("monoize_responses_ws_bytes_total", "input" => "replay")
            .increment(bytes as u64);
        self.source.session = Some(session);
        self.source.sent_at = tokio::time::Instant::now();
        self.source.multiplexed = false;
        self.source.incremental = false;
        self.buffered.clear();
        self.decided = false;
        self.upstream_id = None;
        true
    }

    /// Only reached for an explicit rejection before generation. Never guess
    /// whether a transport error happened before or after the provider billed.
    pub(super) async fn replay(&mut self, mux_rejected: bool) -> bool {
        self.replayed = true;
        self.turn.state.mark_replayed();
        metrics::counter!("monoize_responses_ws_replays_total").increment(1);
        let parent = self.source.matched_parent_public_id.take();
        if let Some(parent_public_id) = parent.filter(|_| !mux_rejected) {
            if let Some(binding) = &self.source.slot.preserve {
                binding.unpublish(&parent_public_id);
            } else if let Some(lease) = self.source.slot.lease.as_ref()
                && let Some(hub) = lease.hub.as_ref()
            {
                let identity = lease.scope.identity.or(self.source.slot.identity);
                hub.unpublish_anchor(identity, &parent_public_id);
                if lease.is_fork() && hub.refuse_fork() {
                    let pool = &self.source.target.pool;
                    pool.reject_forks(lease.scope.static_route);
                }
            }
        }
        let Some(payload) = self.source.payload.take() else {
            self.drop_session().await;
            return false;
        };
        let compact_size = payload.compact_size();
        let Ok(mut payload) = payload.into_value().await else {
            return self.abort_replay("unable to read fallback history").await;
        };
        if let Some(basis) = &mut self.source.basis {
            basis.reset_after_replay();
        }
        // Rejection invalidates the upstream continuation, including the
        // transport token. Never propagate it to a fresh request.
        if let Some(obj) = payload.as_object_mut() {
            obj.shift_remove("stream_id");
            if let Some(metadata) = obj
                .get_mut("client_metadata")
                .and_then(Value::as_object_mut)
            {
                metadata.shift_remove(TURN_STATE_HEADER);
            }
        }
        if self.replay_cancelled() {
            return self
                .abort_replay("WebSocket replay cancelled or route retired")
                .await;
        }
        // Warm replay: when `previous_response_not_found` occurred on a live,
        // non-retiring shared Hub or on the connection's dedicated socket, resend
        // the full `response.create` on the SAME lane instead of tearing down and
        // cold-dialing a new single-stream TCP+TLS+WS connection.
        if let Some(stream_id) = self.warm_replay_tag(mux_rejected) {
            match self.try_warm_replay(payload, compact_size, stream_id).await {
                WarmReplayOutcome::Sent => return true,
                WarmReplayOutcome::Aborted => return false,
                WarmReplayOutcome::Fallback(returned) => payload = returned,
            }
        }
        // Named streams exist only on the dedicated socket; a fresh
        // single-stream dial would drop them.
        if self.source.slot.preserve.is_some() {
            return self
                .abort_pre_write_replay(
                    "upstream_websocket_replay_unavailable",
                    "WebSocket replay unavailable on the dedicated named-stream socket",
                )
                .await;
        }
        self.cold_replay(payload, compact_size).await
    }

    async fn commit_kept_session(&mut self, publish: bool, steers_resolved: bool) {
        let public = self.turn.public_id();
        let slot = &mut self.source.slot;
        let mut session = self.source.session.take();
        slot.channel_id = self.source.target.channel_id.clone();
        slot.policy = self.source.target.policy;
        // A locally interrupted response can have fewer items than the upstream turn.
        slot.last_upstream_id = if self.interrupt_delivery == InterruptDelivery::Unsupported {
            None
        } else {
            self.terminal_id.take()
        };
        slot.last_public_id = Some(public.clone());
        slot.checkpoint = self.source.basis.take();
        slot.last_tip = self.tip.clone();
        slot.pending_steer_parts = self.steering.pending_steer_parts;
        let anchor = if publish {
            self.tip
                .take()
                .zip(slot.last_upstream_id.as_deref())
                .and_then(|(tip, id)| {
                    pool::Anchor::new(id, &public, self.source.target.policy, tip)
                })
        } else {
            None
        };
        if let (Some(binding), Some(anchor)) = (&slot.preserve, &anchor) {
            binding.publish(anchor.clone());
        }
        if let Some(anchor) = anchor.as_ref().filter(|_| self.source.stored) {
            slot.stored.retain(|known| known.public != anchor.public);
            if slot.stored.len() == MAX_STORED_PARENTS {
                slot.stored.pop_front();
            }
            slot.stored.push_back(anchor.clone());
        }
        let stashed_empty = slot.stashed.is_empty();
        let holds_response = slot.last_upstream_id.is_some();
        let mut release_mux_slot = false;
        if let Some(lease) = slot.lease.as_mut() {
            if !self.steering.successor
                && let Some(stream) = &mut lease.stream
            {
                stream.finished();
            }
            lease.publish(anchor, self.source.target.options, holds_response);
            // A failed turn still leaves an idle, healthy socket; only an
            // unread steering successor keeps it bound to this lane.
            lease.reusable = steers_resolved && !self.steering.successor;
            // Recycle the active `stream_id` slot immediately on clean muxed
            // completion so idle pinned connections consume ZERO active slots
            // and ZERO idle watcher tasks while keeping their pinned `Hub` and
            // continuation `Anchor`.
            if lease.hub.is_some()
                && !self.steering.successor
                && !self.interrupt_requested
                && steers_resolved
                && stashed_empty
            {
                lease.release_slot();
                release_mux_slot = true;
            }
        }
        if release_mux_slot {
            if let Some(mut mux_stream) = session.take() {
                mux_stream.close().await;
            }
        } else {
            slot.session = session;
        }
        if self.turn.detached {
            slot.release();
            slot.forget_session_state();
        }
    }

    pub(super) async fn finish(&mut self, keep: bool) {
        let publish = keep
            && self.completed
            && self.steers_resolved()
            && !self.steering.successor
            && self.steering.pending_steer_parts == 0
            && !self.decoder_gone;
        let steers_resolved = self.steers_resolved();
        // `keep` implies a terminal. After `error` or `response.failed` the
        // socket stays open upstream, so it serves the next turn in full.
        // The socket of a client connection ends with it. One that HTTP requests share does not.
        let is_over = self.turn.is_disconnected() && !self.turn.detached;
        if keep && !is_over && !self.decoder_gone {
            self.commit_kept_session(publish, steers_resolved).await;
        } else {
            if let Some(mut session) = self.source.session.take() {
                session.close().await;
            }
            self.source.slot.forget_session_state();
            self.steering.successor = false;
        }
        if self.steering.successor
            && let Ok(mut successor) = self.turn.lane.successor.lock()
        {
            *successor = Some(ResponsesWsSuccessor {
                steer_inputs: std::mem::take(&mut self.steering.accepted_steers)
                    .into_iter()
                    .map(|(_, input)| input)
                    .collect(),
                channel_id: self.source.target.channel_id.clone(),
                upstream_model: self.source.target.upstream_model.clone(),
            });
        }
    }
}
