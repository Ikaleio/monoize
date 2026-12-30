//! Upstream sockets: when a request goes over one, and when HTTP takes it instead.

use super::errors::{Failure, broken_stream, call_failure};
use super::send::Arrival;
use super::*;
use crate::capture::CallSlot;
use crate::monoize_routing::ResponsesTransport;
use crate::upstream::FailureResponse;
use crate::upstream::reader::{FirstFrame, Source};
use crate::upstream_websocket::{
    CachedInputPrefix, History, ResponsesWsControl, ResponsesWsTurnSource, ResponsesWsTurnState,
    TurnOpenError, UpstreamWsTarget,
};

pub(super) enum Socket {
    Open(Box<EventReader>),
    /// The gateway answers a warmup itself, because only a socket can be warmed up.
    Local(Box<EventReader>),
    /// Nothing was sent, so HTTP can take the body.
    Unused(Value),
}

/// Binds the turn of a client socket to its channels. `false` for a warmup that no upstream socket
/// can prepare.
pub(super) fn admit_turn(
    turn: &ResponsesWsTurn,
    attempts: &mut Vec<MonoizeAttempt>,
) -> AppResult<bool> {
    if let Some((channel_id, upstream_model)) = &turn.successor {
        attempts.retain(|attempt| {
            attempt.channel_id == *channel_id && attempt.upstream_model == *upstream_model
        });
        if attempts.is_empty() {
            return Err(lost_successor());
        }
        return Ok(true);
    }
    let has_socket = attempts.first().is_some_and(|attempt| {
        attempt.provider_type == ProviderType::Responses
            && attempt.websocket_supported != Some(false)
            && attempt.responses.transport != ResponsesTransport::Http
    });
    if turn.warmup && !has_socket {
        turn.state.set_local_warmup();
        return Ok(false);
    }
    Ok(true)
}

fn lost_successor() -> AppError {
    AppError::new(
        StatusCode::BAD_GATEWAY,
        "steer_successor_unavailable",
        "the steering successor's upstream WebSocket session is unavailable",
    )
}

impl Call {
    pub(super) async fn open_socket(
        &self,
        attempt: &mut MonoizeAttempt,
        arrival: &mut Arrival,
        body: Value,
        headers: &[(String, String)],
        prefix: Option<&CachedInputPrefix>,
    ) -> Result<Socket, Failure> {
        match attempt.provider_type {
            ProviderType::Urp => {
                self.refuse_unknown_parent()?;
                self.open_remote(attempt, arrival, body, headers).await
            }
            ProviderType::Responses => match self.bypass_reason(attempt, &body) {
                None => {
                    self.open_responses(attempt, arrival, body, headers, prefix)
                        .await
                }
                Some(reason) => {
                    metrics::counter!("monoize_responses_ws_bypass_total", "reason" => reason)
                        .increment(1);
                    self.without_socket(attempt, arrival, body)
                }
            },
            _ => self.without_socket(attempt, arrival, body),
        }
    }

    async fn open_remote(
        &self,
        attempt: &MonoizeAttempt,
        arrival: &mut Arrival,
        body: Value,
        headers: &[(String, String)],
    ) -> Result<Socket, Failure> {
        if attempt.websocket_supported == Some(false) || self.auth.pinned_channel_id.is_some() {
            return Ok(Socket::Unused(body));
        }
        let target = upstream_ws_target(&self.state, attempt, &arrival.model, headers, None, false);
        let Some(mut stream) = self.state.urp_pool.open(target, &body).await else {
            return Ok(Socket::Unused(body));
        };
        arrival.sent_bytes = crate::payload::expanded_json_len(&body);
        let calls = arrival.tap.as_ref().map(|tap| {
            let calls = CallSlot::default();
            calls.set(Some(tap.call_json("websocket", body)));
            calls
        });
        let idle_ms = attempt.runtime().stream_idle_timeout_ms.max(1);
        // From here on as with an HTTP response.
        let reply = self.while_wanted(stream.reply(idle_ms)).await?;
        let reply = reply.map_err(|error| Failure {
            is_final: may_run(attempt, &error),
            ..broken_stream(error, FailureResponse::default())
        })?;
        let mut response = reqwest::Response::from(reply);
        let status = response.status();
        if let Some(call) = calls.as_ref().and_then(CallSlot::get) {
            call.status(status, response.headers());
            response.extensions_mut().insert(call);
        }
        if !status.is_success() {
            let error = upstream::non_success_upstream_error(response, status).await;
            return Err(call_failure(error, attempt.provider_type, self.mask));
        }
        arrival.headers = upstream::forwarded_response_headers(response.headers());
        arrival.response = FailureResponse::from_http(&response);
        let source = Source::Remote {
            stream: Box::new(stream),
            idle_ms,
        };
        let reader = self.reader(attempt, source, Arc::default());
        Ok(Socket::Open(Box::new(reader.recording(calls))))
    }

    fn bypass_reason(&self, attempt: &MonoizeAttempt, body: &Value) -> Option<&'static str> {
        let transport = attempt.responses.transport;
        if attempt.websocket_supported == Some(false) {
            return Some("websocket_unsupported");
        }
        if self.controls.compaction == Some(urp::Compact::Window) {
            return Some("compact_endpoint");
        }
        if transport == ResponsesTransport::Http {
            return Some("http_transport");
        }
        if self.turn.is_some() {
            return None;
        }
        if transport != ResponsesTransport::PreferWs {
            Some("not_prefer_ws")
        } else if body["background"] == true {
            Some("background")
        } else if !attempt.responses.pooled() && crate::payload::ws_spool_bytes(body) > 0 {
            Some("spooled_unpooled")
        } else {
            None
        }
    }

    async fn open_responses(
        &self,
        attempt: &mut MonoizeAttempt,
        arrival: &mut Arrival,
        body: Value,
        headers: &[(String, String)],
        prefix: Option<&CachedInputPrefix>,
    ) -> Result<Socket, Failure> {
        let options = attempt.responses;
        let turn = self.turn.clone().unwrap_or_else(|| {
            let id = uuid::Uuid::new_v4().simple();
            ResponsesWsTurn::for_http(format!("resp_monoize_{id}"), self.gone.clone())
        });
        let tracks_history =
            self.turn.is_some() || options.auto_prefix || options.fork == Some(true);
        let (bytes, history) = match tracks_history {
            true => {
                let metadata = self.sockets.metadata;
                History::measure_with_cached_prefix(&body, options.dialect, metadata, prefix)
            }
            false => (0, None),
        };
        let spool_bytes = crate::payload::ws_spool_bytes(&body);
        arrival.sent_bytes = match history {
            Some(_) if spool_bytes == 0 => bytes,
            _ => crate::payload::expanded_json_len(&body),
        };
        if let Some(tap) = &arrival.tap {
            turn.state.record_for(tap.clone());
        }
        let pinned = self.auth.pinned_channel_id.is_some();
        let identity = self.sockets.transport;
        let target = upstream_ws_target(
            &self.state,
            attempt,
            &arrival.model,
            headers,
            identity,
            pinned,
        );
        let opened =
            sockets::open_turn_source(&turn, target, body, history, &self.auth, spool_bytes);
        let opened = Box::pin(opened).await;
        if opened.is_err() {
            turn.state.stop_recording();
        }
        match opened {
            Ok(source) => {
                if !pinned {
                    remember_websocket_supported(&self.state, attempt, true).await;
                }
                turn.state
                    .set_upstream_kind(sockets::UPSTREAM_KIND_WEBSOCKET);
                arrival.turn = Some(turn.state.clone());
                Ok(Socket::Open(Box::new(self.feed(attempt, source, turn))))
            }
            Err(TurnOpenError::Cold(body)) => self.without_socket(attempt, arrival, body),
            Err(TurnOpenError::Handshake { error, body }) => {
                tracing::debug!(
                    channel_id = %attempt.channel_id,
                    http_status = ?error.http_status,
                    "upstream WebSocket handshake failed; using HTTP: {}",
                    error.message
                );
                // One failure must not turn sockets off for every HTTP client of the channel.
                if !pinned && self.turn.is_some() {
                    remember_websocket_supported(&self.state, attempt, false).await;
                }
                self.without_socket(attempt, arrival, body)
            }
            Err(TurnOpenError::Send(_)) if self.is_gone() => Err(errors::client_gone().into()),
            Err(TurnOpenError::Send(message)) => {
                // The upstream may have the request. Sending it again could run it twice.
                Err(AppError::new(
                    StatusCode::BAD_GATEWAY,
                    "upstream_websocket_delivery_unknown",
                    message,
                )
                .into())
            }
        }
    }

    fn feed(
        &self,
        attempt: &MonoizeAttempt,
        source: ResponsesWsTurnSource,
        turn: ResponsesWsTurn,
    ) -> EventReader {
        let idle_ms = attempt.runtime().stream_idle_timeout_ms.max(1);
        let first_frame = Arc::new(FirstFrame::default());
        let (tx, frames) = mpsc::channel(8);
        let calls = turn.state.recorded_call();
        sockets::spawn_turn_feeder(
            source,
            turn,
            tx,
            idle_ms,
            self.started_at,
            first_frame.clone(),
        );
        self.reader(attempt, Source::Socket { frames, idle_ms }, first_frame)
            .recording(calls)
    }

    /// What the turn of a client socket can do without one to the upstream.
    fn without_socket(
        &self,
        attempt: &MonoizeAttempt,
        arrival: &Arrival,
        body: Value,
    ) -> Result<Socket, Failure> {
        let Some(turn) = &self.turn else {
            return Ok(Socket::Unused(body));
        };
        self.refuse_unknown_parent()?;
        if turn.successor.is_some() {
            return Err(lost_successor().into());
        }
        if turn.warmup {
            let frames = sockets::local_warmup_frames(&arrival.model);
            let source = Source::Local(frames.into_iter());
            let reader = self.reader(attempt, source, Arc::default());
            return Ok(Socket::Local(Box::new(reader)));
        }
        turn.state.set_upstream_kind(sockets::UPSTREAM_KIND_HTTP);
        Ok(Socket::Unused(body))
    }

    /// Only a Responses socket can say whether it knows a parent that this gateway does not. Any
    /// other upstream would answer without the conversation before it.
    fn refuse_unknown_parent(&self) -> Result<(), Failure> {
        let turn = self.turn.as_ref();
        let Some(parent) = turn.and_then(|turn| turn.external_parent.as_ref()) else {
            return Ok(());
        };
        let error = AppError::new(
            StatusCode::BAD_REQUEST,
            "previous_response_not_found",
            format!("Previous response with id '{parent}' not found."),
        );
        // The socket of another channel may still know it.
        Err(Failure::skip(error.with_param("previous_response_id")))
    }

    /// Whether another channel may get the request after a failure on a socket. The upstream has to
    /// have refused it: any other failure can follow a request that runs.
    pub(super) fn may_move_on(&self, turn: &ResponsesWsTurnState, error: &AppError) -> bool {
        let is_running = |turn: &ResponsesWsTurn| {
            !turn.is_disconnected() && *turn.control.borrow() == ResponsesWsControl::Running
        };
        let was_refused = turn.take_create_rejection()
            && (error.reported_error.is_reported()
                || matches!(
                    error.code.as_str(),
                    "upstream_websocket_handshake_failed" | "upstream_websocket_encode_failed"
                ));
        was_refused && !self.is_gone() && self.turn.as_ref().is_none_or(is_running)
    }
}

/// Another Monoize may still run a request whose socket broke, so no other channel may get it.
pub(super) fn may_run(attempt: &MonoizeAttempt, error: &AppError) -> bool {
    attempt.provider_type == ProviderType::Urp
        && error.code == "upstream_websocket_delivery_unknown"
}

/// Everything that shapes the request of a channel. A conversation only continues where all of it
/// is the same.
pub(in crate::handlers) fn continuation_policy(attempt: &MonoizeAttempt) -> Digest {
    sockets::policy_digest(&(
        &attempt.logical_model,
        attempt.provider_transforms(),
        &attempt.runtime().global_transforms,
        &attempt.provider().forwarding,
        &attempt.channel_capability_patch,
        attempt.responses,
    ))
}

/// `identity` tells the clients of one channel apart. It is a hint and no part of the policy.
fn upstream_ws_target(
    state: &Gateway,
    attempt: &MonoizeAttempt,
    upstream_model: &str,
    extra_headers: &[(String, String)],
    identity: Option<Digest>,
    pinned: bool,
) -> UpstreamWsTarget {
    let mut options = attempt.responses;
    let (static_headers, has_dynamic) =
        resolve_static_ws_extra_headers(attempt.extra_headers.as_ref(), &attempt.api_key);
    let mut headers = Vec::with_capacity(1 + extra_headers.len());
    if !extra_headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("authorization"))
    {
        headers.push(sockets::responses_authorization_header(&attempt.api_key));
    }
    headers.extend(
        extra_headers
            .iter()
            .filter(|(name, value)| !value.is_empty() || !upstream::has_transport_default(name))
            .cloned(),
    );
    // A socket that opened with the static headers alone cannot carry this handshake,
    // and a pinned channel must never leave idle sockets or warm workers in the shared pool.
    if has_dynamic || pinned {
        options.min_warm_connections = 0;
    }
    let pool = if pinned {
        Arc::new(sockets::WsPool::default())
    } else {
        state.responses_pool.clone()
    };
    let node_proxy = state.http_clients.global_proxy_url();
    UpstreamWsTarget {
        pool,
        options,
        identity,
        policy: continuation_policy(attempt),
        provider_id: attempt.provider_id.clone(),
        base_url: attempt.upstream_base_url(),
        static_base_url: attempt.base_url.clone(),
        static_headers,
        headers,
        egress: attempt.egress.clone().or_proxy(node_proxy.as_deref()),
        timeout_ms: attempt.request_timeout_ms,
        channel_id: attempt.channel_id.clone(),
        upstream_model: upstream_model.to_owned(),
    }
}
