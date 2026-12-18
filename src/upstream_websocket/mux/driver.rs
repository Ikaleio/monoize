use super::super::*;
use super::table::{Command, DeliveryInput, EmptyDecision, HubCore, IdlePhase1, MAX_NAMES};
use event::{UpstreamEventLifecycle, classify_upstream_event};
use pool::Socket;
use std::sync::Weak;
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::Instant;

fn deliver(
    core: &HubCore,
    id: usize,
    text: String,
    hot_kind: Option<&'static str>,
    value: Option<Value>,
) -> bool {
    let lifecycle = if hot_kind.is_some() {
        UpstreamEventLifecycle::Midstream
    } else if let Some(v) = value.as_ref() {
        classify_upstream_event(v)
    } else {
        UpstreamEventLifecycle::Midstream
    };
    let shared_limit = crate::runtime_settings::current().responses_ws_shared_queue_max_bytes;
    core.deliver_frame(DeliveryInput {
        id,
        lifecycle,
        text,
        hot_kind,
        value,
        shared_limit,
    })
}

#[inline]
fn parse_mux_stream_id(raw_id: &str) -> Option<usize> {
    let first = *raw_id.as_bytes().first()?;
    if !first.is_ascii_digit() || first == b'0' {
        return None;
    }
    let n = raw_id.parse::<usize>().ok()?;
    (n > 0 && n <= MAX_NAMES).then_some(n)
}

enum DriveControl {
    Continue(Option<Instant>),
    Break,
}

fn on_empty_notified(core: &HubCore, idle_until: Option<Instant>) -> DriveControl {
    let has_sessions = match core.on_empty_check() {
        EmptyDecision::Active => return DriveControl::Continue(idle_until),
        EmptyDecision::Close => return DriveControl::Break,
        EmptyDecision::Idle { has_sessions } => has_sessions,
    };
    let settings = crate::runtime_settings::current();
    let ttl_secs = if has_sessions {
        settings.responses_pool_session_ttl_secs
    } else {
        settings.responses_pool_spare_ttl_secs
    };
    let max_age = core.born() + Duration::from_secs(settings.responses_pool_max_age_secs as u64);
    DriveControl::Continue(Some(
        (Instant::now() + Duration::from_secs(ttl_secs as u64)).min(max_age),
    ))
}

fn on_idle_deadline(core: &HubCore, pool: &Weak<WsPool>) -> DriveControl {
    // Phase 1 runs under `table` inside `HubCore`, then drops `table` BEFORE
    // calling `pool.should_keep_idle_hub` so we never invert `book -> table`.
    match core.on_idle_phase1(Instant::now()) {
        IdlePhase1::Active => DriveControl::Continue(None),
        IdlePhase1::CloseNow => DriveControl::Break,
        IdlePhase1::CheckPool => {
            let keep_floor = pool
                .upgrade()
                .is_some_and(|pool| pool.should_keep_idle_hub(core.route(), core.born()));
            if keep_floor {
                let settings = crate::runtime_settings::current();
                let max_age =
                    core.born() + Duration::from_secs(settings.responses_pool_max_age_secs as u64);
                return DriveControl::Continue(Some(
                    (Instant::now()
                        + Duration::from_secs(settings.responses_pool_spare_ttl_secs as u64))
                    .min(max_age),
                ));
            }
            if core.close_if_still_idle() {
                DriveControl::Break
            } else {
                DriveControl::Continue(None)
            }
        }
    }
}

fn handle_incoming_frame(core: &HubCore, pool: &Weak<WsPool>, text: String) -> bool {
    let Ok(mut value) = serde_json::from_str::<Value>(&text) else {
        return true;
    };
    let stream = value
        .as_object_mut()
        .and_then(|obj| obj.remove("stream_id"));
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    let (id, text, hot_kind, parsed) = match stream {
        Some(Value::String(raw_id)) => {
            let Some(id) = parse_mux_stream_id(&raw_id) else {
                return true;
            };
            if kind.starts_with("response.") {
                core.mark_confirmed_mux();
            }
            let hot_kind = if value.get("response").is_none() {
                hot_midstream_event_static(kind)
            } else {
                None
            };
            let stripped = serde_json::to_string(&value).expect("event JSON");
            let parsed = hot_kind.is_none().then_some(value);
            (id, stripped, hot_kind, parsed)
        }
        None => {
            if kind != "error" && !kind.starts_with("response.") {
                return false;
            }
            // An untagged frame can only be attributed if this socket
            // has never served a second lane. Do not guess or replay.
            if let Some(pool) = pool.upgrade() {
                pool.reject_mux(core.route());
            }
            if core.close_on_untagged_frame() {
                return true;
            }
            (1, text, None, Some(value))
        }
        _ => return true,
    };
    deliver(core, id, text, hot_kind, parsed)
}

pub(super) async fn drive(
    mut socket: Socket,
    _permit: OwnedSemaphorePermit,
    core: Arc<HubCore>,
    mut commands: mpsc::Receiver<Command>,
    pool: Weak<WsPool>,
) {
    let mut idle_until: Option<Instant> = None;
    loop {
        tokio::select! {
            _ = core.empty_notified() => match on_empty_notified(&core, idle_until) {
                DriveControl::Continue(next) => idle_until = next,
                DriveControl::Break => break,
            },
            _ = async { if let Some(end) = idle_until { tokio::time::sleep_until(end).await } }, if idle_until.is_some() => {
                match on_idle_deadline(&core, &pool) {
                    DriveControl::Continue(next) => idle_until = next,
                    DriveControl::Break => break,
                }
            }
            command = commands.recv() => {
                let Some(cmd) = command else { break };
                if !core.accept_command(&cmd) {
                    let _ = cmd
                        .sent
                        .send(Err("upstream WS stream closed before send".into()));
                    continue;
                }
                idle_until = None;
                let result = timeout(cmd.write_timeout, socket.send_text(cmd.text))
                    .await
                    .unwrap_or_else(|_| Err("upstream WS write timed out".into()));
                let failed = result.is_err();
                let _ = cmd.sent.send(result);
                if failed {
                    break;
                }
            }
            next = socket.next_text() => {
                let Ok(Some(text)) = next else { break };
                if handle_incoming_frame(&core, &pool, text) {
                    break;
                }
            }
        }
    }
    core.shutdown();
    let _ = timeout(Duration::from_secs(1), socket.close()).await;
    if let Some(pool) = pool.upgrade() {
        pool.wake(core.route());
    }
}
